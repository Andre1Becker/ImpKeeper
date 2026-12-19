import { describe, expect, it } from 'vitest';
import {
  BOARD_STAGE_IDS,
  BOARD_STAGE_LABELS,
  DEFAULT_TASK_VIEW,
  EVENT_SCHEMA_VERSION,
  TASK_STATUSES,
  TASK_VIEW_IDS,
  TASK_VIEW_LABELS,
  boardStageForStatus,
  buildBoardColumns,
  buildTaskRow,
  buildTaskRows,
  buildTimelineRows,
  formatRecordedUtc,
  recordedSpanText,
  waitReasonText,
  type EventEnvelope,
  type EventType,
  type FixtureScenario,
  type FixtureTask,
} from '../src/index';

const MARKER = 'hidden-reasoning-marker-must-not-render';

function event(
  seq: number,
  taskId: string,
  type: EventType,
  payload: Record<string, unknown>,
  createdAt: number,
): EventEnvelope {
  return {
    seq,
    project_id: 'project-test',
    task_id: taskId,
    type,
    payload,
    state_version: seq,
    created_at: createdAt,
    schema_version: EVENT_SCHEMA_VERSION,
  };
}

function task(
  id: string,
  title: string,
  status: string,
  events: EventEnvelope[],
  waitReason: string | null = null,
): FixtureTask {
  return {
    id,
    title,
    status,
    waitReason,
    messages: [],
    events,
    retentionFloor: null,
    nextEligibleAt: null,
  };
}

function scenario(tasks: FixtureTask[], dependencies: FixtureScenario['dependencies'] = []) {
  return {
    id: 'scenario-test',
    kicker: 'Fixture',
    title: 'Fixture scenario',
    tasks,
    pendingApproval: null,
    changedFiles: [],
    dependencies,
  } satisfies FixtureScenario;
}

describe('shared task view model', () => {
  it('defines the conversation default and the shared task views in order', () => {
    expect([...TASK_VIEW_IDS]).toEqual(['conversation', 'list', 'board', 'timeline', 'knowledge']);
    expect(DEFAULT_TASK_VIEW).toBe('conversation');
    expect(TASK_VIEW_LABELS.list).toBe('List');
    expect(TASK_VIEW_LABELS.board).toBe('Board');
    expect(TASK_VIEW_LABELS.timeline).toBe('Timeline');
    expect(TASK_VIEW_LABELS.knowledge).toBe('Knowledge');
  });

  it('maps all 16 WP01 statuses to fixed board stages and unknown to an explicit column', () => {
    const used = new Set<string>();
    for (const status of TASK_STATUSES) {
      const stage = boardStageForStatus(status);
      expect(BOARD_STAGE_IDS).toContain(stage);
      expect(stage).not.toBe('unknown');
      used.add(stage);
    }
    expect(TASK_STATUSES).toHaveLength(16);
    expect([...used].sort()).toEqual(
      ['active', 'blocked', 'finished', 'paused', 'queued', 'waiting'].sort(),
    );
    const fixedMapping = {
      draft: 'queued',
      queued: 'queued',
      planning: 'active',
      running: 'active',
      waiting: 'waiting',
      waiting_for_approval: 'waiting',
      waiting_for_quota: 'waiting',
      retrying: 'active',
      verifying: 'active',
      paused: 'paused',
      reconciling: 'active',
      stopped: 'paused',
      completed: 'finished',
      failed: 'finished',
      cancelled: 'finished',
      blocked: 'blocked',
    } as const;
    for (const [status, stage] of Object.entries(fixedMapping)) {
      expect(boardStageForStatus(status), status).toBe(stage);
    }
    expect(boardStageForStatus('invented')).toBe('unknown');
    expect(BOARD_STAGE_IDS).toEqual([
      'queued',
      'active',
      'waiting',
      'paused',
      'blocked',
      'finished',
      'unknown',
    ]);
    expect(BOARD_STAGE_LABELS.unknown).toBe('Unknown');
  });

  it('derives one shared row per task and never leaks payload free text or reasoning', () => {
    const stream = [
      event(1, 'task-a', 'task_created', { title: 'Recorded', reasoning: MARKER }, 1_000),
      event(
        2,
        'task-a',
        'task_status_changed',
        { status: 'waiting_for_approval', wait_reason: 'approval', reasoning_content: MARKER },
        1_060,
      ),
    ];
    const one = scenario(
      [task('task-a', 'Fix cache', 'waiting_for_approval', stream, 'approval')],
      [],
    );
    const rows = buildTaskRows(one, '');
    expect(rows).toHaveLength(1);
    const row = rows[0]!;
    expect(row.stage).toBe('waiting');
    expect(row.eventCount).toBe(2);
    expect(row.firstSeq).toBe(1);
    expect(row.lastSeq).toBe(2);
    expect(row.latestActivity).toBe('Status: Waiting for approval');
    expect(row.waitReasonText).toBe('Approval');
    expect(JSON.stringify(rows)).not.toContain(MARKER);
    expect(buildTaskRow(one, one.tasks[0]!)).toEqual(row);
  });

  it('filters tasks by a trimmed case-insensitive title query with an empty state', () => {
    const base = scenario([
      task('task-a', 'Prepare patch snapshot', 'completed', []),
      task('task-b', 'Independent verification', 'blocked', []),
    ]);
    expect(buildTaskRows(base, '').map((row) => row.id)).toEqual(['task-a', 'task-b']);
    expect(buildTaskRows(base, '  VERIFICATION ').map((row) => row.id)).toEqual(['task-b']);
    expect(buildTaskRows(base, 'no-such-task')).toEqual([]);
  });

  it('puts every row in exactly one board column and unknown status in the unknown column', () => {
    const base = scenario([
      task('task-a', 'Queued task', 'queued', []),
      task('task-b', 'Running task', 'running', []),
      task('task-c', 'Mystery task', 'invented', []),
    ]);
    const rows = buildTaskRows(base, '');
    const columns = buildBoardColumns(rows);
    expect(columns.map((column) => column.stage)).toEqual([...BOARD_STAGE_IDS]);
    const placed = columns.flatMap((column) => column.rows.map((row) => row.id));
    expect(placed.sort()).toEqual(['task-a', 'task-b', 'task-c']);
    expect(new Set(placed).size).toBe(3);
    expect(columns.find((column) => column.stage === 'unknown')?.rows.map((row) => row.id)).toEqual(
      ['task-c'],
    );
    expect(columns.find((column) => column.stage === 'queued')?.rows.map((r) => r.id)).toEqual([
      'task-a',
    ]);
    expect(columns.find((column) => column.stage === 'blocked')?.rows).toEqual([]);
  });

  it('orders the timeline by recorded timestamps and sequences only, events-less tasks last', () => {
    const base = scenario([
      task('task-late', 'Later recorded task', 'running', [
        event(5, 'task-late', 'task_created', {}, 2_000),
      ]),
      task('task-early', 'Early recorded task', 'completed', [
        event(1, 'task-early', 'task_created', {}, 1_000),
      ]),
      task('task-none', 'Unrecorded task', 'queued', []),
    ]);
    const ordered = buildTimelineRows(buildTaskRows(base, ''));
    expect(ordered.map((row) => row.id)).toEqual(['task-early', 'task-late', 'task-none']);
    expect(recordedSpanText(ordered[0]!)).toBe('00:16–00:16 UTC · seq 1');
    expect(recordedSpanText(ordered[2]!)).toBe('No recorded events');

    const tied = scenario([
      task('task-b', 'Same time later seq', 'running', [
        event(3, 'task-b', 'task_created', {}, 1_000),
      ]),
      task('task-a', 'Same time earlier seq', 'running', [
        event(2, 'task-a', 'task_created', {}, 1_000),
      ]),
    ]);
    expect(buildTimelineRows(buildTaskRows(tied, '')).map((row) => row.id)).toEqual([
      'task-a',
      'task-b',
    ]);
  });

  it('formats recorded UTC timestamps deterministically and labels unknown wait reasons', () => {
    expect(formatRecordedUtc(0)).toBe('00:00');
    expect(formatRecordedUtc(3_661)).toBe('01:01');
    expect(formatRecordedUtc(null)).toBe('--:--');
    const multi = scenario([
      task('task-a', 'Two events', 'running', [
        event(3, 'task-a', 'task_created', {}, 60),
        event(4, 'task-a', 'task_status_changed', { status: 'running' }, 120),
      ]),
    ]);
    expect(recordedSpanText(buildTaskRow(multi, multi.tasks[0]!))).toBe(
      '00:01–00:02 UTC · seq 3–4',
    );
    expect(waitReasonText(task('task-a', 'X', 'waiting', [], null))).toBe(
      'No recorded wait reason',
    );
    expect(waitReasonText(task('task-a', 'X', 'waiting', [], 'quota'))).toBe('Quota');
    expect(waitReasonText(task('task-a', 'X', 'waiting', [], 'future'))).toBe(
      'Unknown wait reason',
    );

    const nonMonotonic = scenario([
      task('task-a', 'Non-monotonic timestamps', 'running', [
        event(1, 'task-a', 'task_created', {}, 2_000),
        event(2, 'task-a', 'task_status_changed', { status: 'running' }, 1_000),
      ]),
      task('task-b', 'Middle recorded time', 'running', [
        event(3, 'task-b', 'task_created', {}, 1_500),
      ]),
    ]);
    const rowA = buildTaskRow(nonMonotonic, nonMonotonic.tasks[0]!);
    expect(rowA.firstCreatedAt).toBe(1_000);
    expect(rowA.lastCreatedAt).toBe(2_000);
    expect(recordedSpanText(rowA)).toBe('00:16–00:33 UTC · seq 1–2');
    expect(buildTimelineRows(buildTaskRows(nonMonotonic, '')).map((row) => row.id)).toEqual([
      'task-a',
      'task-b',
    ]);
  });

  it('derives task dependencies from the shared scenario graph for the inspector', () => {
    const base = scenario(
      [task('task-a', 'Build', 'completed', []), task('task-b', 'Verify', 'blocked', [])],
      [
        { fromTaskId: 'task-a', toTaskId: 'task-b', satisfied: false },
        { fromTaskId: 'task-a', toTaskId: 'task-b', satisfied: true },
      ],
    );
    const blocked = buildTaskRow(base, base.tasks[1]!);
    expect(blocked.blockedBy).toEqual(['task-a']);
    expect(blocked.blocks).toEqual([]);
    expect(blocked.dependencies).toEqual([
      { direction: 'blockedBy', taskId: 'task-a', satisfied: false },
      { direction: 'blockedBy', taskId: 'task-a', satisfied: true },
    ]);
    const builder = buildTaskRow(base, base.tasks[0]!);
    expect(builder.blockedBy).toEqual([]);
    expect(builder.blocks).toEqual(['task-b', 'task-b']);
    expect(builder.dependencies.every((link) => link.direction === 'blocks')).toBe(true);
  });
});
