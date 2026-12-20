import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  EVENT_SCHEMA_VERSION,
  OFFICE_BUBBLE_VERBS,
  OFFICE_DRINKS,
  OFFICE_DRINK_LABELS,
  OFFICE_MAX_DELIVERIES,
  OFFICE_MAX_RECEIPTS,
  OFFICE_MOTION_STATES,
  OFFICE_PAYLOAD_INVALID,
  OFFICE_PERMANENT_DESKS,
  OFFICE_PROJECTION_CONTRACT_VERSION,
  OFFICE_ROLE_LABELS,
  OFFICE_SHARED_SEATS,
  OFFICE_SLOT_STATES,
  OFFICE_TOKEN_MAX,
  OFFICE_TOOL_NOT_RECORDED,
  OFFICE_WORKER_STATE_ICONS,
  OFFICE_WORKER_STATE_LABELS,
  OFFICE_WORKER_STATES,
  TASK_STATUSES,
  isOfficeToken,
  officeReplayInput,
  officeReplayPoints,
  officeReplayProjection,
  parseEventEnvelope,
  projectOffice,
  type EventEnvelope,
  type EventType,
  type OfficeProjectionInput,
  type OfficeSlotFact,
  type OfficeSlotState,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const rustSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-core/src/activity_achievements.rs'),
  'utf8',
);

const MARKER = 'hidden-reasoning-marker-must-not-render';
const PROJECT = 'project-test';
const BASE = 1_768_000_000;

function event(
  seq: number,
  taskId: string,
  type: EventType,
  payload: Record<string, unknown>,
  createdAt = BASE + seq * 60,
  projectId = PROJECT,
): EventEnvelope {
  return {
    seq,
    project_id: projectId,
    task_id: taskId,
    type,
    payload,
    state_version: Math.max(1, seq),
    created_at: createdAt,
    schema_version: EVENT_SCHEMA_VERSION,
  };
}

function created(seq: number, taskId: string, createdAt?: number): EventEnvelope {
  return event(seq, taskId, 'task_created', { title: 'Recorded task' }, createdAt);
}

function status(seq: number, taskId: string, to: string, createdAt?: number): EventEnvelope {
  return event(
    seq,
    taskId,
    'task_status_changed',
    { from: 'queued', to, reasoning: MARKER, note: MARKER },
    createdAt,
  );
}

function slot(
  taskId: string,
  name: string,
  state: OfficeSlotState,
  startedAt: number,
  finishedAt: number | null = null,
  receipts = 0,
): OfficeSlotFact {
  return {
    task_id: taskId,
    slot: name,
    state,
    started_at: startedAt,
    finished_at: finishedAt,
    receipts,
  };
}

function input(
  tasks: { task_id: string; status: string }[],
  events: EventEnvelope[],
  slots: OfficeSlotFact[] = [],
): OfficeProjectionInput {
  return { project_id: PROJECT, events, tasks, slots };
}

function expectInvalid(value: OfficeProjectionInput) {
  expect(projectOffice(value)).toEqual({ ok: false, label: OFFICE_PAYLOAD_INVALID });
}

function ok(value: OfficeProjectionInput) {
  const result = projectOffice(value);
  if (!result.ok) {
    throw new Error(`projection failed: ${result.label}`);
  }
  return result.value;
}

describe('WP17 office projection contract', () => {
  it('binds the fixed vocabulary and bounds to the Rust projector source', () => {
    expect(OFFICE_PROJECTION_CONTRACT_VERSION).toBe(1);
    expect(OFFICE_PERMANENT_DESKS).toBe(4);
    expect(OFFICE_SHARED_SEATS).toBe(2);
    expect(OFFICE_MAX_DELIVERIES).toBe(8);
    expect(OFFICE_MAX_RECEIPTS).toBe(16);
    expect(OFFICE_TOKEN_MAX).toBe(64);
    expect(OFFICE_DRINKS).toEqual(['coffee', 'tea', 'water', 'energy']);
    expect(OFFICE_SLOT_STATES).toEqual([
      'started',
      'verified',
      'required_failed',
      'optional_failed',
    ]);
    expect(OFFICE_WORKER_STATES).toEqual(['working', 'waiting', 'blocked', 'reconciling']);
    expect(OFFICE_BUBBLE_VERBS).toHaveLength(18);
    expect(OFFICE_BUBBLE_VERBS).toContain('handing over');
    expect(rustSource).toContain('PERMANENT_DESKS: usize = 4;');
    expect(rustSource).toContain('SHARED_SEATS: usize = 2;');
    expect(rustSource).toContain('MAX_OFFICE_DELIVERIES: usize = 8;');
    expect(rustSource).toContain('MAX_VERIFIED_RECEIPTS: u32 = 16;');
    expect(rustSource).toContain('MAX_ACTIVITY_TOKEN_CHARS: usize = 64;');
    for (const state of OFFICE_SLOT_STATES) {
      expect(rustSource).toContain(`"${state}"`);
    }
    for (const pool of ['permanent', 'shared', 'lead', 'subagent'] as const) {
      expect(rustSource).toContain(`"${pool}"`);
    }
    for (const drink of OFFICE_DRINKS) {
      expect(rustSource).toContain(
        `Self::${drink === 'coffee' ? 'Coffee' : drink === 'tea' ? 'Tea' : drink === 'water' ? 'Water' : 'Energy'} => "${drink}"`,
      );
    }
    for (const state of OFFICE_WORKER_STATES) {
      expect(rustSource).toContain(`"${state}"`);
    }
    for (const verb of OFFICE_BUBBLE_VERBS.filter((verb) => verb !== 'planning')) {
      expect(rustSource).toContain(`"${verb}"`);
    }
    expect(OFFICE_PAYLOAD_INVALID).toBe('interface_office_payload');
  });

  it('validates bounded office tokens', () => {
    expect(isOfficeToken('project-tidepool')).toBe(true);
    expect(isOfficeToken('task:slot_1.a-b')).toBe(true);
    expect(isOfficeToken('a'.repeat(64))).toBe(true);
    expect(isOfficeToken('a'.repeat(65))).toBe(false);
    expect(isOfficeToken('')).toBe(false);
    expect(isOfficeToken('has space')).toBe(false);
    expect(isOfficeToken('slash/name')).toBe(false);
    expect(isOfficeToken('ünïcode')).toBe(false);
    expect(isOfficeToken(7)).toBe(false);
  });
});

describe('projectOffice deterministic world', () => {
  it('renders an empty office with permanent desks, ambient flags and the whiteboard', () => {
    const projection = ok(
      input(
        [{ task_id: 'task-a', status: 'completed' }],
        [created(1, 'task-a'), status(2, 'task-a', 'running'), status(3, 'task-a', 'completed')],
      ),
    );
    expect(projection.floor).toEqual({ project_id: PROJECT });
    expect(projection.desks).toEqual([
      { index: 0, occupant: null },
      { index: 1, occupant: null },
      { index: 2, occupant: null },
      { index: 3, occupant: null },
    ]);
    expect(projection.shared_desk.seats).toEqual([
      { index: 0, occupant: null },
      { index: 1, occupant: null },
    ]);
    expect(projection.workers).toEqual([]);
    expect(projection.waiting_count).toBe(0);
    expect(projection.whiteboard.completed_task_ids).toEqual(['task-a']);
    expect(projection.deliveries).toEqual([]);
    expect(projection.ambient).toEqual({ plant_motion: true, window_motion: true });
    expect(JSON.stringify(projection)).not.toContain(MARKER);
  });

  it('maps states and speech-bubble verbs from recorded events without payload text', () => {
    const projection = ok(
      input(
        [
          { task_id: 'task-run', status: 'running' },
          { task_id: 'task-wait', status: 'waiting_for_approval' },
          { task_id: 'task-blocked', status: 'blocked' },
          { task_id: 'task-reconcile', status: 'reconciling' },
        ],
        [
          created(1, 'task-run'),
          status(2, 'task-run', 'running'),
          event(3, 'task-run', 'checkpoint_saved', { step: MARKER, reasoning: MARKER }),
          created(4, 'task-wait'),
          status(5, 'task-wait', 'waiting_for_approval'),
          created(6, 'task-blocked'),
          status(7, 'task-blocked', 'blocked'),
          created(8, 'task-reconcile'),
          status(9, 'task-reconcile', 'reconciling'),
          event(10, 'task-reconcile', 'eta_updated', {
            scope: 'task',
            reasoning: MARKER,
          }),
        ],
      ),
    );
    expect(projection.workers).toEqual([
      expect.objectContaining({
        worker_id: 'lead:task-run',
        role: 'lead',
        task_id: 'task-run',
        slot: null,
        seat: { pool: 'permanent', index: 0 },
        state: 'working',
        speech_bubble: 'saving',
        laptop: true,
        drink: 'coffee',
      }),
      expect.objectContaining({
        worker_id: 'lead:task-wait',
        seat: { pool: 'permanent', index: 1 },
        state: 'waiting',
        speech_bubble: 'waiting',
        drink: 'tea',
      }),
      expect.objectContaining({
        worker_id: 'lead:task-blocked',
        seat: { pool: 'permanent', index: 2 },
        state: 'blocked',
        speech_bubble: 'blocked',
        drink: 'water',
      }),
      expect.objectContaining({
        worker_id: 'lead:task-reconcile',
        seat: { pool: 'permanent', index: 3 },
        state: 'reconciling',
        speech_bubble: 'checking',
        drink: 'energy',
      }),
    ]);
    for (const worker of projection.workers) {
      expect(OFFICE_BUBBLE_VERBS).toContain(worker.speech_bubble);
    }
    // Informational `eta_updated` never replaced the recorded status bubble.
    expect(projection.workers[3]?.speech_bubble).toBe('checking');
    expect(JSON.stringify(projection)).not.toContain(MARKER);
    expect(JSON.stringify(projection)).not.toContain('Recorded task');
  });

  it('keeps a worker on its seat and drink through retries, steering and handovers', () => {
    const projection = ok(
      input(
        [{ task_id: 'task-stable', status: 'running' }],
        [
          created(1, 'task-stable'),
          status(2, 'task-stable', 'running'),
          status(3, 'task-stable', 'retrying'),
          event(4, 'task-stable', 'task_steered', { note: MARKER }),
          event(5, 'task-stable', 'task_handover_recorded', { kind: 'session_rotation' }),
          status(6, 'task-stable', 'running'),
        ],
      ),
    );
    expect(projection.workers).toHaveLength(1);
    expect(projection.workers[0]).toMatchObject({
      worker_id: 'lead:task-stable',
      seat: { pool: 'permanent', index: 0 },
      drink: 'coffee',
      state: 'working',
      speech_bubble: 'working',
    });
  });

  it('seats four leads, counts the fifth off-screen and never lists waiting workers', () => {
    const tasks = ['task-1', 'task-2', 'task-3', 'task-4', 'task-5'].map((taskId) => ({
      task_id: taskId,
      status: 'running',
    }));
    const events: EventEnvelope[] = [];
    let seq = 1;
    for (const task of tasks) {
      events.push(created(seq, task.task_id), status(seq + 1, task.task_id, 'running'));
      seq += 2;
    }
    const projection = ok(input(tasks, events));
    expect(projection.workers).toHaveLength(4);
    expect(projection.workers.map((worker) => worker.task_id)).toEqual([
      'task-1',
      'task-2',
      'task-3',
      'task-4',
    ]);
    expect(projection.workers.map((worker) => worker.drink)).toEqual([
      'coffee',
      'tea',
      'water',
      'energy',
    ]);
    expect(projection.waiting_count).toBe(1);
    expect(JSON.stringify(projection)).not.toContain('task-5');
  });

  it('re-admits a freed seat with the next drink ordinal and counts zero-length assignments out', () => {
    const projection = ok(
      input(
        [
          { task_id: 'task-a', status: 'completed' },
          { task_id: 'task-b', status: 'running' },
        ],
        [
          created(1, 'task-a', 100),
          status(2, 'task-a', 'completed', 200),
          created(3, 'task-b', 200),
          status(4, 'task-b', 'running', 200),
        ],
      ),
    );
    // task-a occupied seat 0 first (admission ordinal 0); task-b starts at the
    // same timestamp task-a ends (end events sort before starts) and receives
    // admission ordinal 1 on seat 0.
    expect(projection.workers).toEqual([
      expect.objectContaining({
        worker_id: 'lead:task-b',
        seat: { pool: 'permanent', index: 0 },
        drink: 'tea',
      }),
    ]);
    expect(projection.waiting_count).toBe(0);

    const zeroLength = ok(
      input(
        [
          { task_id: 'task-zero', status: 'cancelled' },
          { task_id: 'task-b', status: 'running' },
        ],
        [
          created(1, 'task-zero', 100),
          status(2, 'task-zero', 'cancelled', 100),
          created(3, 'task-b', 100),
          status(4, 'task-b', 'running', 100),
        ],
      ),
    );
    // The zero-length assignment never occupies a seat or advances the seat's
    // admission ordinal, so task-b still receives ordinal 0 (coffee).
    expect(zeroLength.workers).toEqual([
      expect.objectContaining({
        worker_id: 'lead:task-b',
        seat: { pool: 'permanent', index: 0 },
        drink: 'coffee',
      }),
    ]);
  });

  it('seats shared subagents deterministically and counts shared waiting', () => {
    const projection = ok(
      input(
        [{ task_id: 'task-lead', status: 'running' }],
        [created(1, 'task-lead'), status(2, 'task-lead', 'running')],
        [
          slot('task-lead', 'slot-zero', 'optional_failed', 100, 100),
          slot('task-lead', 'slot-a', 'started', 100),
          slot('task-lead', 'slot-b', 'started', 100),
          slot('task-lead', 'slot-c', 'started', 100),
        ],
      ),
    );
    expect(projection.shared_desk.seats.map((seat) => seat.occupant?.worker_id ?? null)).toEqual([
      'subagent:task-lead:slot-a',
      'subagent:task-lead:slot-b',
    ]);
    expect(projection.shared_desk.seats.map((seat) => seat.occupant?.drink ?? null)).toEqual([
      'coffee',
      'tea',
    ]);
    // The zero-length assignment never advances the admission ordinal: slot-a
    // on shared seat 0 still carries ordinal 0 and therefore coffee.
    const sharedWorkers = projection.workers.filter((worker) => worker.role === 'subagent');
    expect(sharedWorkers).toHaveLength(2);
    expect(sharedWorkers.every((worker) => worker.laptop)).toBe(true);
    expect(sharedWorkers.every((worker) => worker.slot !== null)).toBe(true);
    expect(projection.waiting_count).toBe(1);
    expect(JSON.stringify(projection)).not.toContain('slot-c');
    // Workers are listed in seat order: permanent desks then shared seats.
    expect(projection.workers.map((worker) => worker.seat)).toEqual([
      { pool: 'permanent', index: 0 },
      { pool: 'shared', index: 0 },
      { pool: 'shared', index: 1 },
    ]);
  });

  it('ends a started subagent slot with its terminal parent task', () => {
    const projection = ok(
      input(
        [{ task_id: 'task-lead', status: 'completed' }],
        [created(1, 'task-lead', 100), status(2, 'task-lead', 'completed', 200)],
        [slot('task-lead', 'slot-a', 'started', 150)],
      ),
    );
    expect(projection.workers).toEqual([]);
    expect(projection.shared_desk.seats.every((seat) => seat.occupant === null)).toBe(true);
    expect(projection.waiting_count).toBe(0);
  });

  it('lists verified-receipt deliveries capped to the newest eight and drops unverified rows', () => {
    const slots = [slot('task-lead', 'slot-noreceipt', 'verified', 100, 150, 0)];
    for (let index = 0; index < 10; index += 1) {
      slots.push(slot('task-lead', `slot-${index}`, 'verified', 100, 200 + index, index + 1));
    }
    slots.push(slot('task-lead', 'slot-failed', 'required_failed', 100, 900, 4));
    const projection = ok(
      input(
        [{ task_id: 'task-lead', status: 'running' }],
        [created(1, 'task-lead'), status(2, 'task-lead', 'running')],
        slots,
      ),
    );
    expect(projection.deliveries).toHaveLength(OFFICE_MAX_DELIVERIES);
    expect(projection.deliveries).toEqual([
      { task_id: 'task-lead', slot: 'slot-2', from_desk: 'shared', to_desk: 'lead', receipts: 3 },
      { task_id: 'task-lead', slot: 'slot-3', from_desk: 'shared', to_desk: 'lead', receipts: 4 },
      { task_id: 'task-lead', slot: 'slot-4', from_desk: 'shared', to_desk: 'lead', receipts: 5 },
      { task_id: 'task-lead', slot: 'slot-5', from_desk: 'shared', to_desk: 'lead', receipts: 6 },
      { task_id: 'task-lead', slot: 'slot-6', from_desk: 'shared', to_desk: 'lead', receipts: 7 },
      { task_id: 'task-lead', slot: 'slot-7', from_desk: 'shared', to_desk: 'lead', receipts: 8 },
      { task_id: 'task-lead', slot: 'slot-8', from_desk: 'shared', to_desk: 'lead', receipts: 9 },
      { task_id: 'task-lead', slot: 'slot-9', from_desk: 'shared', to_desk: 'lead', receipts: 10 },
    ]);
    expect(JSON.stringify(projection.deliveries)).not.toContain('slot-noreceipt');
    expect(JSON.stringify(projection.deliveries)).not.toContain('slot-failed');
  });

  it('records the whiteboard in first-completion order with duplicate completions counted once', () => {
    const projection = ok(
      input(
        [
          { task_id: 'task-b', status: 'completed' },
          { task_id: 'task-a', status: 'completed' },
          { task_id: 'task-c', status: 'failed' },
        ],
        [
          created(1, 'task-b'),
          created(2, 'task-a'),
          status(3, 'task-a', 'completed'),
          status(4, 'task-b', 'completed'),
          status(5, 'task-b', 'completed'),
          created(6, 'task-c'),
          status(7, 'task-c', 'failed'),
        ],
      ),
    );
    expect(projection.whiteboard.completed_task_ids).toEqual(['task-a', 'task-b']);
  });

  it('is deterministic, replayable and never mutates its input', () => {
    const value = input(
      [{ task_id: 'task-a', status: 'running' }],
      [
        created(1, 'task-a'),
        status(2, 'task-a', 'running'),
        event(3, 'task-a', 'task_steered', { note: MARKER }),
      ],
      [slot('task-a', 'slot-a', 'started', 100)],
    );
    const snapshot = structuredClone(value);
    const first = projectOffice(value);
    const second = projectOffice(value);
    expect(first).toEqual(second);
    expect(value).toEqual(snapshot);
    // Replaying the same stored facts in a fresh object yields the same office.
    expect(projectOffice(JSON.parse(JSON.stringify(value)) as OfficeProjectionInput)).toEqual(
      first,
    );
  });

  it('accepts a queue-only task with the fallback starting bubble', () => {
    const projection = ok(input([{ task_id: 'task-q', status: 'queued' }], [created(1, 'task-q')]));
    expect(projection.workers[0]).toMatchObject({
      state: 'waiting',
      speech_bubble: 'starting',
      drink: 'coffee',
    });
  });
});

describe('projectOffice fail-closed validation', () => {
  const base = () =>
    input(
      [{ task_id: 'task-a', status: 'running' }],
      [created(1, 'task-a'), status(2, 'task-a', 'running')],
    );

  it('rejects structurally malformed input and unknown fields fail-closed', () => {
    // Missing or non-array fields must return the fixed label, never throw.
    expect(projectOffice(null as never)).toEqual({ ok: false, label: OFFICE_PAYLOAD_INVALID });
    expect(projectOffice([] as never)).toEqual({ ok: false, label: OFFICE_PAYLOAD_INVALID });
    const tasks = [{ task_id: 'task-a', status: 'running' }];
    const events = [created(1, 'task-a'), status(2, 'task-a', 'running')];
    expect(projectOffice({ project_id: PROJECT, events, tasks } as never)).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
    expect(projectOffice({ project_id: PROJECT, events: null, tasks, slots: [] } as never)).toEqual(
      { ok: false, label: OFFICE_PAYLOAD_INVALID },
    );
    expect(projectOffice({ project_id: PROJECT, events, tasks: null, slots: [] } as never)).toEqual(
      { ok: false, label: OFFICE_PAYLOAD_INVALID },
    );
    expect(projectOffice({ project_id: PROJECT, events, tasks, slots: null } as never)).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
    expect(
      projectOffice({ project_id: PROJECT, events, tasks: [null], slots: [] } as never),
    ).toEqual({ ok: false, label: OFFICE_PAYLOAD_INVALID });
    expect(
      projectOffice({ project_id: PROJECT, events: [null], tasks, slots: [] } as never),
    ).toEqual({ ok: false, label: OFFICE_PAYLOAD_INVALID });
    expect(projectOffice({ project_id: PROJECT, events, tasks, slots: [null] } as never)).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
    expectInvalid(
      input(tasks, [
        created(1, 'task-a'),
        { ...status(2, 'task-a', 'running'), payload: null as never },
      ]),
    );
    // Exact key sets mirror the Rust deny_unknown_fields structs.
    expectInvalid({ ...base(), extra: true } as never);
    expectInvalid(input([{ task_id: 'task-a', status: 'running', extra: true } as never], events));
    expectInvalid(
      input(tasks, events, [{ ...slot('task-a', 'slot-a', 'started', 100), extra: true } as never]),
    );
    expectInvalid(
      input(tasks, [
        created(1, 'task-a'),
        { ...status(2, 'task-a', 'running'), extra: true } as never,
      ]),
    );
  });

  it('rejects malformed identities, tasks and events', () => {
    expectInvalid({ ...base(), project_id: '' });
    expectInvalid({ ...base(), project_id: 'bad project' });
    expectInvalid({ ...base(), project_id: 'p'.repeat(65) });
    expectInvalid(
      input(
        [
          { task_id: 'task-a', status: 'running' },
          { task_id: 'task-a', status: 'running' },
        ],
        [created(1, 'task-a'), status(2, 'task-a', 'running')],
      ),
    );
    expectInvalid(input([{ task_id: 'task-bad', status: 'invented' }], [created(1, 'task-bad')]));
    expectInvalid(input([{ task_id: 'task-a', status: 'running' }], [], []));
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(1, 'task-other'), status(2, 'task-a', 'running')],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [
          created(1, 'task-a'),
          event(2, 'task-a', 'task_status_changed', { to: 'running' }, BASE + 120, 'project-other'),
        ],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(1, 'task-a'), { ...status(2, 'task-a', 'running'), schema_version: 2 }],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(1, 'task-a'), { ...status(2, 'task-a', 'running'), state_version: 0 }],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(1, 'task-a'), { ...status(2, 'task-a', 'running'), state_version: -1 }],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(1, 'task-a', -1), status(2, 'task-a', 'running')],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [{ ...created(0, 'task-a') }, status(2, 'task-a', 'running')],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(2, 'task-a'), status(1, 'task-a', 'running')],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(1, 'task-a'), status(1, 'task-a', 'running')],
      ),
    );
    // Final recorded status must equal the stored task fact.
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'verifying' }],
        [created(1, 'task-a'), status(2, 'task-a', 'running')],
      ),
    );
    // A terminal event cannot predate the recorded creation time.
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'completed' }],
        [created(1, 'task-a', 500), status(2, 'task-a', 'completed', 400)],
      ),
    );
    // Task ids and event task ids are bounded tokens.
    expectInvalid(
      input(
        [{ task_id: 'bad task', status: 'running' }],
        [created(1, 'bad task'), status(2, 'bad task', 'running')],
      ),
    );
  });

  it('rejects app-scoped events and malformed status payloads', () => {
    for (const type of [
      'owner_interaction_recorded',
      'restart_recovery_recorded',
      'achievement_unlocked',
    ] as const) {
      expectInvalid(
        input(
          [{ task_id: 'task-a', status: 'running' }],
          [
            created(1, 'task-a'),
            status(2, 'task-a', 'running'),
            event(3, 'task-a', type, { kind: 'workspace_opened' }),
          ],
        ),
      );
    }
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(1, 'task-a'), event(2, 'task-a', 'task_status_changed', { from: 'queued' })],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(1, 'task-a'), event(2, 'task-a', 'task_status_changed', { to: 'invented' })],
      ),
    );
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'running' }],
        [created(1, 'task-a'), event(2, 'task-a', 'task_status_changed', { to: 7 })],
      ),
    );
  });

  it('rejects malformed delegation-slot facts', () => {
    const tasks = [{ task_id: 'task-a', status: 'running' }];
    const events = [created(1, 'task-a'), status(2, 'task-a', 'running')];
    expectInvalid(
      input(tasks, events, [
        slot('task-a', 'slot-a', 'started', 100),
        slot('task-a', 'slot-a', 'started', 200),
      ]),
    );
    expectInvalid(input(tasks, events, [slot('task-other', 'slot-a', 'started', 100)]));
    expectInvalid(input(tasks, events, [slot('task-a', 'slot-a', 'started', 100, null, 17)]));
    expectInvalid(
      input(tasks, events, [{ ...slot('task-a', 'slot-a', 'started', 100), receipts: -1 }]),
    );
    expectInvalid(input(tasks, events, [slot('task-a', 'slot-a', 'started', 100, 150)]));
    expectInvalid(input(tasks, events, [slot('task-a', 'slot-a', 'verified', 100, null, 1)]));
    expectInvalid(input(tasks, events, [slot('task-a', 'slot-a', 'verified', 100, 99, 1)]));
    expectInvalid(
      input(
        tasks,
        events,
        [slot('task-a', 'slot-a', 'verified', 100, 150, 1)].map((value) => ({
          ...value,
          started_at: -1,
        })),
      ),
    );
    expectInvalid(input(tasks, events, [slot('task-a', 'slot-a', 'verified', 100.5, 150, 1)]));
    expectInvalid(
      input(tasks, events, [
        { ...slot('task-a', 'slot-a', 'verified', 100, 150, 1), state: 'invented' as never },
      ]),
    );
    expectInvalid(input(tasks, events, [slot('task-a', 'bad slot', 'started', 100)]));
    expectInvalid(
      input(
        tasks,
        events,
        [slot('bad task', 'slot-a', 'started', 100, null, 0)].map((value) => ({
          ...value,
          task_id: 'bad task',
        })),
      ),
    );
    // A still-started slot cannot begin after its terminal parent task ended.
    expectInvalid(
      input(
        [{ task_id: 'task-a', status: 'completed' }],
        [created(1, 'task-a', 100), status(2, 'task-a', 'completed', 200)],
        [slot('task-a', 'slot-a', 'started', 250)],
      ),
    );
    const valid = ok(
      input(tasks, events, [
        slot('task-a', 'slot-a', 'verified', 100, 100, 16),
        slot('task-a', 'slot-b', 'started', 100, null, 0),
      ]),
    );
    expect(valid.workers).toHaveLength(2);
  });
});

describe('Rust-generated golden office projections', () => {
  const golden = JSON.parse(
    readFileSync(path.join(here, 'fixtures/office-rust-golden.json'), 'utf8'),
  ) as {
    generated_by: string;
    contract: string;
    cases: {
      name: string;
      input: {
        project_id: string;
        events: unknown[];
        tasks: { task_id: string; status: string }[];
        slots: OfficeSlotFact[];
      };
      projection: Record<string, unknown>;
    }[];
  };

  it('matches every projection the WP17 Rust projector emits for the same recorded facts', () => {
    expect(golden.generated_by).toContain('office_ui_golden');
    expect(golden.contract).toBe('docs/contracts/activity-achievements-contracts.md');
    expect(golden.cases.map((entry) => entry.name)).toEqual([
      'question',
      'coding',
      'goal',
      'eta',
      'shared-waiting',
      'delivery-cap',
      'motion-verbs',
      'effect-verbs',
      'calling-verb',
      'reconciling-slots',
      'handover-verb',
    ]);
    let hasWaiting = false;
    let hasShared = false;
    let hasDelivery = false;
    let hasWhiteboard = false;
    const drinks = new Set<string>();
    const verbs = new Set<string>();
    const states = new Set<string>();
    for (const entry of golden.cases) {
      const events: EventEnvelope[] = [];
      for (const raw of entry.input.events) {
        const parsed = parseEventEnvelope(raw);
        expect(parsed.ok, `${entry.name} event envelope`).toBe(true);
        if (parsed.ok) {
          events.push(parsed.value);
        }
      }
      const result = projectOffice({
        project_id: entry.input.project_id,
        events,
        tasks: entry.input.tasks,
        slots: entry.input.slots,
      });
      expect(result.ok, `${entry.name} projection`).toBe(true);
      if (result.ok) {
        expect(result.value, `${entry.name} projection`).toEqual(entry.projection);
        if (result.value.waiting_count > 0) {
          hasWaiting = true;
        }
        if (result.value.shared_desk.seats.some((seat) => seat.occupant !== null)) {
          hasShared = true;
        }
        if (result.value.deliveries.length > 0) {
          hasDelivery = true;
        }
        if (result.value.whiteboard.completed_task_ids.length > 0) {
          hasWhiteboard = true;
        }
        for (const worker of result.value.workers) {
          drinks.add(worker.drink);
          states.add(worker.state);
          verbs.add(worker.speech_bubble);
          expect(OFFICE_BUBBLE_VERBS).toContain(worker.speech_bubble);
        }
      }
    }
    expect(hasWaiting).toBe(true);
    expect(hasShared).toBe(true);
    expect(hasDelivery).toBe(true);
    expect(hasWhiteboard).toBe(true);
    expect([...drinks].sort()).toEqual(['coffee', 'energy', 'tea', 'water']);
    expect([...states].sort()).toEqual(['blocked', 'reconciling', 'waiting', 'working']);
    // Every emitted bubble verb of the contract is exercised by a golden case;
    // `planning` belongs to the closed vocabulary but the mapping emits `working`.
    expect([...verbs].sort()).toEqual(
      [
        'adjusting',
        'blocked',
        'calling',
        'checking',
        'confirming',
        'handing over',
        'packing',
        'paused',
        'preparing',
        'recording',
        'retrying',
        'saving',
        'starting',
        'stopped',
        'verifying',
        'waiting',
        'working',
      ].sort(),
    );
    expect(TASK_STATUSES).toContain('waiting_for_quota');
  });
});

describe('WP17 office recorded-point replay slicing', () => {
  const BASE_REPLAY = 1_000_000;

  function replayInput(): OfficeProjectionInput {
    return input(
      [
        { task_id: 'task-a', status: 'completed' },
        { task_id: 'task-b', status: 'running' },
      ],
      [
        created(1, 'task-a', BASE_REPLAY),
        status(2, 'task-a', 'running', BASE_REPLAY + 60),
        created(3, 'task-b', BASE_REPLAY + 120),
        status(4, 'task-b', 'running', BASE_REPLAY + 180),
        status(5, 'task-a', 'completed', BASE_REPLAY + 240),
      ],
      [
        slot('task-a', 'slot-early', 'verified', BASE_REPLAY + 30, BASE_REPLAY + 90, 2),
        slot('task-b', 'slot-later', 'started', BASE_REPLAY + 120, null, 0),
        slot('task-b', 'slot-after', 'verified', BASE_REPLAY + 300, BASE_REPLAY + 360, 1),
      ],
    );
  }

  function sliced(cutSeq: number): OfficeProjectionInput {
    const result = officeReplayInput(replayInput(), cutSeq);
    if (!result.ok) {
      throw new Error(`replay slice failed: ${result.label}`);
    }
    return result.value;
  }

  function replayOk(cutSeq: number | null) {
    const result = officeReplayProjection(replayInput(), cutSeq);
    if (!result.ok) {
      throw new Error(`replay projection failed: ${result.label}`);
    }
    return result.value;
  }

  it('binds the inspector and motion presentation constants', () => {
    expect(OFFICE_TOOL_NOT_RECORDED).toBe('Not recorded');
    expect(OFFICE_ROLE_LABELS).toEqual({ lead: 'Lead', subagent: 'Subagent' });
    expect(OFFICE_WORKER_STATE_LABELS).toEqual({
      working: 'Working',
      waiting: 'Waiting',
      blocked: 'Blocked',
      reconciling: 'Reconciling',
    });
    for (const state of OFFICE_WORKER_STATES) {
      expect(OFFICE_WORKER_STATE_ICONS[state]).toMatch(/^ph-/);
    }
    expect(OFFICE_DRINK_LABELS).toEqual({
      coffee: 'Coffee',
      tea: 'Tea',
      water: 'Water',
      energy: 'Energy',
    });
    expect(OFFICE_MOTION_STATES).toEqual(['running', 'paused']);
  });

  it('lists only earlier recorded points with sequence, task id and type', () => {
    const result = officeReplayPoints(replayInput());
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.value).toEqual([
        { seq: 1, task_id: 'task-a', type: 'task_created' },
        { seq: 2, task_id: 'task-a', type: 'task_status_changed' },
        { seq: 3, task_id: 'task-b', type: 'task_created' },
        { seq: 4, task_id: 'task-b', type: 'task_status_changed' },
      ]);
    }
    // A single recorded event has no earlier point.
    const single = input(
      [{ task_id: 'task-a', status: 'queued' }],
      [event(1, 'task-a', 'task_created', { title: 'Recorded task' }, BASE_REPLAY)],
    );
    expect(officeReplayPoints(single)).toEqual({ ok: true, value: [] });
    // Malformed or empty streams fail closed.
    expect(officeReplayPoints({ ...replayInput(), events: [] })).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
    expect(
      officeReplayPoints({ ...replayInput(), events: [status(1, 'task-a', 'running')] }),
    ).toEqual({ ok: false, label: OFFICE_PAYLOAD_INVALID });
    expect(
      officeReplayPoints({
        ...replayInput(),
        events: [created(2, 'task-a', BASE_REPLAY), created(1, 'task-b', BASE_REPLAY + 60)],
      }),
    ).toEqual({ ok: false, label: OFFICE_PAYLOAD_INVALID });
    expect(officeReplayPoints({ ...replayInput(), events: null as never })).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
  });

  it('rejects cut points that are not earlier recorded events and malformed facts', () => {
    const facts = replayInput();
    for (const cut of [0, 5, 6, 999, -1, 2.5, Number.NaN]) {
      expect(officeReplayInput(facts, cut)).toEqual({
        ok: false,
        label: OFFICE_PAYLOAD_INVALID,
      });
      expect(officeReplayProjection(facts, cut)).toEqual({
        ok: false,
        label: OFFICE_PAYLOAD_INVALID,
      });
    }
    expect(officeReplayInput({ ...facts, tasks: [] }, 3)).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
    expect(
      officeReplayInput(
        {
          ...facts,
          events: facts.events.map((event, index) => (index === 0 ? { ...event, seq: 0 } : event)),
        },
        3,
      ),
    ).toEqual({ ok: false, label: OFFICE_PAYLOAD_INVALID });
    // A slot visible at the cut whose task has not been created fails closed.
    const orphanSlot = input(
      [
        { task_id: 'task-a', status: 'running' },
        { task_id: 'task-b', status: 'running' },
      ],
      [
        created(1, 'task-a', BASE_REPLAY),
        created(2, 'task-b', BASE_REPLAY + 120),
        status(3, 'task-a', 'running', BASE_REPLAY + 180),
        status(4, 'task-b', 'running', BASE_REPLAY + 240),
      ],
      [slot('task-b', 'slot-x', 'started', BASE_REPLAY, null, 0)],
    );
    expect(projectOffice(orphanSlot).ok).toBe(true);
    expect(officeReplayInput(orphanSlot, 1)).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
  });

  it('derives recorded events, task statuses and slot lifecycles as of the cut instant', () => {
    const atSeq3 = sliced(3);
    expect(atSeq3.events.map((entry) => entry.seq)).toEqual([1, 2, 3]);
    expect(atSeq3.tasks).toEqual([
      { task_id: 'task-a', status: 'running' },
      { task_id: 'task-b', status: 'queued' },
    ]);
    expect(atSeq3.slots).toEqual([
      {
        task_id: 'task-a',
        slot: 'slot-early',
        state: 'verified',
        started_at: BASE_REPLAY + 30,
        finished_at: BASE_REPLAY + 90,
        receipts: 2,
      },
      {
        task_id: 'task-b',
        slot: 'slot-later',
        state: 'started',
        started_at: BASE_REPLAY + 120,
        finished_at: null,
        receipts: 0,
      },
    ]);
    const projection = replayOk(3);
    expect(projection.whiteboard.completed_task_ids).toEqual([]);
    expect(projection.workers.map((worker) => [worker.worker_id, worker.state])).toEqual([
      ['lead:task-a', 'working'],
      ['lead:task-b', 'waiting'],
      ['subagent:task-b:slot-later', 'waiting'],
    ]);
    expect(projection.deliveries).toEqual([
      {
        task_id: 'task-a',
        slot: 'slot-early',
        from_desk: 'shared',
        to_desk: 'lead',
        receipts: 2,
      },
    ]);

    // An unsettled slot at the cut is started with no receipts, never a
    // verified delivery or a settled state from later recorded facts.
    const atSeq2 = sliced(2);
    expect(atSeq2.slots).toEqual([
      {
        task_id: 'task-a',
        slot: 'slot-early',
        state: 'started',
        started_at: BASE_REPLAY + 30,
        finished_at: null,
        receipts: 0,
      },
    ]);
    const early = replayOk(2);
    expect(early.deliveries).toEqual([]);
    expect(early.workers.map((worker) => [worker.worker_id, worker.state])).toEqual([
      ['lead:task-a', 'working'],
      ['subagent:task-a:slot-early', 'working'],
    ]);

    // A task created after the cut does not exist yet at that point.
    const atSeq1 = sliced(1);
    expect(atSeq1.tasks).toEqual([{ task_id: 'task-a', status: 'queued' }]);
    expect(atSeq1.slots).toEqual([]);
  });

  it('is deterministic, equal to the live projection at live and immutable', () => {
    const facts = replayInput();
    const before = JSON.stringify(facts);
    const first = officeReplayProjection(facts, 3);
    const second = officeReplayProjection(facts, 3);
    expect(first).toEqual(second);
    const live = projectOffice(facts);
    expect(officeReplayProjection(facts, null)).toEqual(live);
    expect(JSON.stringify(facts)).toBe(before);
    // Cut to an earlier point and jump back to live reproduces the live office.
    const earlier = officeReplayProjection(facts, 2);
    expect(earlier.ok).toBe(true);
    expect(officeReplayProjection(facts, null)).toEqual(live);
    if (live.ok) {
      expect(replayOk(null)).toEqual(live.value);
      expect(replayOk(4).whiteboard.completed_task_ids).toEqual([]);
      expect(replayOk(null).whiteboard.completed_task_ids).toEqual(['task-a']);
    }
    // Hidden reasoning or payload free text never reaches a replayed office.
    expect(JSON.stringify(first)).not.toContain(MARKER);
  });

  it('lists only earlier points whose derived slice the projector accepts', () => {
    const facts = input(
      [
        { task_id: 'task-a', status: 'running' },
        { task_id: 'task-b', status: 'queued' },
      ],
      [
        created(1, 'task-a', BASE_REPLAY),
        event(
          2,
          'task-b',
          'task_status_changed',
          { from: 'queued', to: 'running' },
          BASE_REPLAY + 60,
        ),
        created(3, 'task-b', BASE_REPLAY + 120),
        status(4, 'task-a', 'running', BASE_REPLAY + 180),
      ],
    );
    expect(projectOffice(facts).ok).toBe(true);
    const points = officeReplayPoints(facts);
    expect(points.ok).toBe(true);
    if (points.ok) {
      // seq 2 records a status event of a task whose task_created lies after
      // the cut, so that slice cannot project and the point is not offered.
      expect(points.value.map((point) => point.seq)).toEqual([1, 3]);
    }
    expect(officeReplayInput(facts, 2)).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
    expect(officeReplayProjection(facts, 2)).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
  });

  it('fails closed on non-monotonic recorded timestamps at the cut', () => {
    const facts = input(
      [{ task_id: 'task-a', status: 'running' }],
      [created(1, 'task-a', BASE_REPLAY + 600), status(2, 'task-a', 'running', BASE_REPLAY)],
    );
    // The full input projects, but the cut at seq 2 sees an earlier event
    // recorded after the cut event's instant, so the slice fails closed.
    expect(projectOffice(facts).ok).toBe(true);
    expect(officeReplayInput(facts, 2)).toEqual({
      ok: false,
      label: OFFICE_PAYLOAD_INVALID,
    });
    const points = officeReplayPoints(facts);
    expect(points.ok).toBe(true);
    if (points.ok) {
      expect(points.value.map((point) => point.seq)).toEqual([1]);
    }
  });
});
