import { describe, expect, it } from 'vitest';
import {
  BOARD_STAGE_IDS,
  BOARD_STAGE_LABELS,
  DEFAULT_TASK_VIEW,
  EVENT_SCHEMA_VERSION,
  GOAL_STATE_IDS,
  GOAL_STATE_LABELS,
  GRAPH_CYCLE_REASON,
  TASK_STATUSES,
  TASK_VIEW_IDS,
  TASK_VIEW_LABELS,
  boardStageForStatus,
  buildAgentsView,
  buildBoardColumns,
  buildDependencyGraph,
  buildGoalView,
  buildTaskRow,
  buildTaskRows,
  buildTimelineRows,
  formatRecordedUtc,
  formatRecordedUtcDateTime,
  recordedSpanText,
  waitReasonText,
  type EventEnvelope,
  type EventType,
  type FixtureAgent,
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

function scenario(
  tasks: FixtureTask[],
  dependencies: FixtureScenario['dependencies'] = [],
  agents: FixtureAgent[] = [],
) {
  return {
    id: 'scenario-test',
    kicker: 'Fixture',
    title: 'Fixture scenario',
    tasks,
    pendingApproval: null,
    changedFiles: [],
    dependencies,
    agents,
    officeSlots: [],
  } satisfies FixtureScenario;
}

describe('shared task view model', () => {
  it('defines the conversation default and the shared task views in order', () => {
    expect([...TASK_VIEW_IDS]).toEqual([
      'conversation',
      'list',
      'board',
      'timeline',
      'graph',
      'agents',
      'goals',
      'knowledge',
      'office',
      'vault',
      'extensions',
      'security',
      'analytics',
      'scheduler',
      'optimization',
    ]);
    expect(DEFAULT_TASK_VIEW).toBe('conversation');
    expect(TASK_VIEW_LABELS.list).toBe('List');
    expect(TASK_VIEW_LABELS.board).toBe('Board');
    expect(TASK_VIEW_LABELS.timeline).toBe('Timeline');
    expect(TASK_VIEW_LABELS.graph).toBe('Graph');
    expect(TASK_VIEW_LABELS.agents).toBe('Agents');
    expect(TASK_VIEW_LABELS.goals).toBe('Goals');
    expect(TASK_VIEW_LABELS.knowledge).toBe('Knowledge');
    expect(TASK_VIEW_LABELS.office).toBe('Office');
    expect(TASK_VIEW_LABELS.vault).toBe('Vault');
    expect(TASK_VIEW_LABELS.extensions).toBe('Extensions');
    expect(TASK_VIEW_LABELS.security).toBe('Security');
    expect(TASK_VIEW_LABELS.analytics).toBe('Analytics');
    expect(TASK_VIEW_LABELS.scheduler).toBe('Scheduler');
    expect(TASK_VIEW_LABELS.optimization).toBe('Optimization');
    expect([...GOAL_STATE_IDS]).toEqual(['failed', 'blocked', 'completed', 'in_progress']);
    expect(GOAL_STATE_LABELS).toEqual({
      failed: 'Failed',
      blocked: 'Blocked',
      completed: 'Completed',
      in_progress: 'In progress',
    });
    expect(GRAPH_CYCLE_REASON).toBe('Recorded dependency cycle');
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

  it('formats recorded UTC date-times across a day/year boundary and extended years', () => {
    expect(formatRecordedUtcDateTime(0)).toBe('1970-01-01 00:00');
    expect(formatRecordedUtcDateTime(1_767_225_540)).toBe('2025-12-31 23:59');
    expect(formatRecordedUtcDateTime(1_767_225_600)).toBe('2026-01-01 00:00');
    expect(formatRecordedUtcDateTime(8_640_000_000_000)).toBe('275760-09-13 00:00');
    expect(formatRecordedUtcDateTime(null)).toBe('--:--');
    expect(formatRecordedUtcDateTime(Number.NaN)).toBe('--:--');
    expect(formatRecordedUtcDateTime(Number.POSITIVE_INFINITY)).toBe('--:--');
    expect(formatRecordedUtcDateTime(1e20)).toBe('--:--');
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

  it('derives graph layers from recorded dependencies only, in deterministic order', () => {
    const base = scenario(
      [
        task('task-a', 'Root A', 'completed', []),
        task('task-b', 'Root B', 'running', []),
        task('task-c', 'Child', 'blocked', []),
        task('task-d', 'Leaf', 'queued', []),
      ],
      [
        { fromTaskId: 'task-b', toTaskId: 'task-c', satisfied: false },
        { fromTaskId: 'task-a', toTaskId: 'task-c', satisfied: true },
        { fromTaskId: 'task-c', toTaskId: 'task-d', satisfied: false },
      ],
    );
    const graph = buildDependencyGraph(base, buildTaskRows(base, ''));
    expect(graph.kind).toBe('graph');
    if (graph.kind !== 'graph') {
      return;
    }
    expect(graph.layers.map((layer) => layer.depth)).toEqual([0, 1, 2]);
    expect(graph.layers.map((layer) => layer.rows.map((row) => row.id))).toEqual([
      ['task-a', 'task-b'],
      ['task-c'],
      ['task-d'],
    ]);
    expect(graph.edges).toEqual([
      { fromTaskId: 'task-b', toTaskId: 'task-c', satisfied: false },
      { fromTaskId: 'task-a', toTaskId: 'task-c', satisfied: true },
      { fromTaskId: 'task-c', toTaskId: 'task-d', satisfied: false },
    ]);

    const noDeps = scenario([task('task-a', 'Only', 'running', [])]);
    const isolated = buildDependencyGraph(noDeps, buildTaskRows(noDeps, ''));
    expect(isolated).toEqual({
      kind: 'graph',
      layers: [{ depth: 0, rows: [expect.objectContaining({ id: 'task-a' })] }],
      edges: [],
    });

    const filtered = buildDependencyGraph(base, buildTaskRows(base, 'leaf'));
    expect(filtered.kind).toBe('graph');
    if (filtered.kind === 'graph') {
      expect(filtered.layers.map((layer) => layer.rows.map((row) => row.id))).toEqual([['task-d']]);
      expect(filtered.edges).toEqual([]);
      expect(filtered.layers[0]?.depth).toBe(0);
    }

    const empty = buildDependencyGraph(base, []);
    expect(empty.kind).toBe('graph');
    if (empty.kind === 'graph') {
      expect(empty.layers).toEqual([]);
      expect(empty.edges).toEqual([]);
    }
  });

  it('fails a recorded dependency cycle closed without layers or edges', () => {
    const cyclic = scenario(
      [task('task-x', 'X', 'running', []), task('task-y', 'Y', 'running', [])],
      [
        { fromTaskId: 'task-x', toTaskId: 'task-y', satisfied: false },
        { fromTaskId: 'task-y', toTaskId: 'task-x', satisfied: true },
      ],
    );
    expect(buildDependencyGraph(cyclic, buildTaskRows(cyclic, ''))).toEqual({
      kind: 'cycle',
      reason: GRAPH_CYCLE_REASON,
    });
    const selfLoop = scenario(
      [task('task-x', 'X', 'running', [])],
      [{ fromTaskId: 'task-x', toTaskId: 'task-x', satisfied: false }],
    );
    expect(buildDependencyGraph(selfLoop, buildTaskRows(selfLoop, ''))).toEqual({
      kind: 'cycle',
      reason: GRAPH_CYCLE_REASON,
    });
    const filteredCycle = buildDependencyGraph(cyclic, [buildTaskRow(cyclic, cyclic.tasks[0]!)]);
    expect(filteredCycle.kind).toBe('graph');
  });

  it('builds agent rows from recorded assignments with an unassigned group', () => {
    const base = scenario(
      [
        task('task-a', 'Alpha work', 'running', []),
        task('task-b', 'Beta work', 'queued', []),
        task('task-c', 'Gamma work', 'completed', []),
      ],
      [],
      [
        { id: 'agent-a', name: 'Alpha agent', taskIds: ['task-a'] },
        { id: 'agent-b', name: 'Beta agent', taskIds: ['task-c'] },
      ],
    );
    const view = buildAgentsView(base, buildTaskRows(base, ''));
    expect(
      view.agents.map((agent) => ({
        id: agent.id,
        name: agent.name,
        tasks: agent.tasks.map((row) => row.id),
      })),
    ).toEqual([
      { id: 'agent-a', name: 'Alpha agent', tasks: ['task-a'] },
      { id: 'agent-b', name: 'Beta agent', tasks: ['task-c'] },
    ]);
    expect(view.unassigned.map((row) => row.id)).toEqual(['task-b']);
    expect(JSON.stringify(view)).not.toContain(MARKER);

    const filtered = buildAgentsView(base, buildTaskRows(base, 'gamma'));
    expect(filtered.agents[0]?.tasks).toEqual([]);
    expect(filtered.agents[1]?.tasks.map((row) => row.id)).toEqual(['task-c']);
    expect(filtered.unassigned).toEqual([]);

    const none = scenario([task('task-a', 'No agents', 'running', [])]);
    expect(buildAgentsView(none, buildTaskRows(none, ''))).toEqual({
      agents: [],
      unassigned: [expect.objectContaining({ id: 'task-a' })],
    });
  });

  it('derives the goal state with fixed precedence from recorded tasks only', () => {
    const completed = scenario([
      task('task-a', 'Build', 'completed', []),
      task('task-b', 'Verify', 'completed', []),
    ]);
    const completedView = buildGoalView(completed, buildTaskRows(completed, ''));
    expect(completedView.state).toBe('completed');
    expect(completedView.stateLabel).toBe('Completed');
    expect(completedView.taskCount).toBe(2);
    expect(completedView.completedCount).toBe(2);
    expect(completedView.blockedCount).toBe(0);
    expect(completedView.kicker).toBe('Fixture');
    expect(completedView.title).toBe('Fixture scenario');

    const running = scenario([
      task('task-a', 'Build', 'completed', []),
      task('task-b', 'Verify', 'running', []),
    ]);
    expect(buildGoalView(running, buildTaskRows(running, '')).state).toBe('in_progress');

    const blocked = scenario(
      [task('task-a', 'Build', 'completed', []), task('task-b', 'Verify', 'running', [])],
      [{ fromTaskId: 'task-a', toTaskId: 'task-b', satisfied: false }],
    );
    const blockedView = buildGoalView(blocked, buildTaskRows(blocked, ''));
    expect(blockedView.state).toBe('blocked');
    expect(blockedView.stateLabel).toBe('Blocked');
    expect(blockedView.completedCount).toBe(1);
    expect(blockedView.blockedCount).toBe(1);

    const blockedStatus = scenario([task('task-a', 'Blocked task', 'blocked', [])]);
    expect(buildGoalView(blockedStatus, buildTaskRows(blockedStatus, '')).state).toBe('blocked');

    const failed = scenario(
      [task('task-a', 'Failed task', 'failed', []), task('task-b', 'Waiting task', 'queued', [])],
      [{ fromTaskId: 'task-a', toTaskId: 'task-b', satisfied: false }],
    );
    expect(buildGoalView(failed, buildTaskRows(failed, '')).state).toBe('failed');

    const completedWithUnsatisfied = scenario(
      [task('task-a', 'A', 'completed', []), task('task-b', 'B', 'completed', [])],
      [{ fromTaskId: 'task-a', toTaskId: 'task-b', satisfied: false }],
    );
    expect(
      buildGoalView(completedWithUnsatisfied, buildTaskRows(completedWithUnsatisfied, '')).state,
    ).toBe('blocked');

    const filtered = buildGoalView(completed, buildTaskRows(completed, 'build'));
    expect(filtered.rows.map((row) => row.id)).toEqual(['task-a']);
    expect(filtered.state).toBe('completed');
    expect(filtered.taskCount).toBe(2);
  });
});
