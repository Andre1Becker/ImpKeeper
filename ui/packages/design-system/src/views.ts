/**
 * Shared read-only task views over the validated WP12 fixture model.
 *
 * List, board, timeline and the inspector task-detail section all derive from
 * the same rows built here. The model only reads validated fixture fields,
 * recorded event envelopes and the whitelisted activity presentation; it never
 * reads payload free text or hidden reasoning and never invents progress,
 * percentages or timestamps.
 */

import { activityItem } from './activity';
import { taskEtaDisplay, type TaskEtaDisplay } from './eta';
import { waitReasonLabel, type TaskStatus } from './events';
import type { FixtureScenario, FixtureTask } from './fixtures';

export const TASK_VIEW_IDS = [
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
] as const;
export type TaskViewId = (typeof TASK_VIEW_IDS)[number];
/** The conversation stays the default Workbench centre view. */
export const DEFAULT_TASK_VIEW: TaskViewId = 'conversation';
export const TASK_VIEW_LABELS: Record<TaskViewId, string> = {
  conversation: 'Conversation',
  list: 'List',
  board: 'Board',
  timeline: 'Timeline',
  graph: 'Graph',
  agents: 'Agents',
  goals: 'Goals',
  knowledge: 'Knowledge',
  office: 'Office',
  vault: 'Vault',
  extensions: 'Extensions',
  security: 'Security',
  analytics: 'Analytics',
  scheduler: 'Scheduler',
  optimization: 'Optimization',
};
export const TASK_VIEW_SWITCHER_LABEL = 'Project view';

export type BoardStageId =
  'queued' | 'active' | 'waiting' | 'paused' | 'blocked' | 'finished' | 'unknown';

export const BOARD_STAGE_IDS: readonly BoardStageId[] = [
  'queued',
  'active',
  'waiting',
  'paused',
  'blocked',
  'finished',
  'unknown',
];

export const BOARD_STAGE_LABELS: Record<BoardStageId, string> = {
  queued: 'Queued',
  active: 'Active',
  waiting: 'Waiting',
  paused: 'Paused or stopped',
  blocked: 'Blocked',
  finished: 'Finished',
  unknown: 'Unknown',
};

/** Fixed mapping of all 16 WP01 task statuses to one board stage column. */
const BOARD_STAGE_BY_STATUS: Record<TaskStatus, BoardStageId> = {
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
};

/** Unknown statuses land in the explicit unknown column, never a guessed stage. */
export function boardStageForStatus(status: string): BoardStageId {
  if ((Object.keys(BOARD_STAGE_BY_STATUS) as string[]).includes(status)) {
    return BOARD_STAGE_BY_STATUS[status as TaskStatus];
  }
  return 'unknown';
}

export interface TaskDependencyLink {
  direction: 'blockedBy' | 'blocks';
  taskId: string;
  satisfied: boolean;
}

export interface TaskRow {
  id: string;
  title: string;
  status: string;
  waitReason: string | null;
  stage: BoardStageId;
  waitReasonText: string;
  blockedBy: string[];
  blocks: string[];
  dependencies: TaskDependencyLink[];
  eventCount: number;
  firstSeq: number | null;
  lastSeq: number | null;
  firstCreatedAt: number | null;
  lastCreatedAt: number | null;
  latestActivity: string | null;
  /** One shared ETA decision, identical in list, board, timeline and inspector. */
  eta: TaskEtaDisplay;
}

export interface BoardColumn {
  stage: BoardStageId;
  label: string;
  rows: TaskRow[];
}

/** Recorded event timestamps render as UTC HH:MM so output is environment-neutral. */
export function formatRecordedUtc(unixSeconds: number | null): string {
  if (unixSeconds === null || !Number.isFinite(unixSeconds)) {
    return '--:--';
  }
  const date = new Date(unixSeconds * 1000);
  if (Number.isNaN(date.getTime())) {
    return '--:--';
  }
  // Derive hours and minutes directly so extended-year dates do not shift the
  // `HH:MM` slice of `toISOString()`.
  const hours = String(date.getUTCHours()).padStart(2, '0');
  const minutes = String(date.getUTCMinutes()).padStart(2, '0');
  return `${hours}:${minutes}`;
}

/**
 * Recorded range timestamps render as UTC `YYYY-MM-DD HH:MM` so a multi-day
 * window or comparison period keeps its date. Extended years are padded to at
 * least four digits; invalid or null values keep the `--:--` fallback.
 */
export function formatRecordedUtcDateTime(unixSeconds: number | null): string {
  if (unixSeconds === null || !Number.isFinite(unixSeconds)) {
    return '--:--';
  }
  const date = new Date(unixSeconds * 1000);
  if (Number.isNaN(date.getTime())) {
    return '--:--';
  }
  const year = String(date.getUTCFullYear()).padStart(4, '0');
  const month = String(date.getUTCMonth() + 1).padStart(2, '0');
  const day = String(date.getUTCDate()).padStart(2, '0');
  const hours = String(date.getUTCHours()).padStart(2, '0');
  const minutes = String(date.getUTCMinutes()).padStart(2, '0');
  return `${year}-${month}-${day} ${hours}:${minutes}`;
}

export function recordedSpanText(row: TaskRow): string {
  if (row.eventCount === 0 || row.firstSeq === null || row.lastSeq === null) {
    return 'No recorded events';
  }
  const seqSpan =
    row.firstSeq === row.lastSeq ? `seq ${row.firstSeq}` : `seq ${row.firstSeq}–${row.lastSeq}`;
  const timeSpan = `${formatRecordedUtc(row.firstCreatedAt)}–${formatRecordedUtc(row.lastCreatedAt)} UTC`;
  return `${timeSpan} · ${seqSpan}`;
}

export function waitReasonText(task: FixtureTask): string {
  if (task.waitReason === null) {
    return 'No recorded wait reason';
  }
  return waitReasonLabel(task.waitReason) ?? 'Unknown wait reason';
}

/** One shared task row used by every view and the inspector detail section. */
export function buildTaskRow(scenario: FixtureScenario, task: FixtureTask): TaskRow {
  const dependencies = scenario.dependencies;
  const blockedBy = dependencies
    .filter((dependency) => dependency.toTaskId === task.id && !dependency.satisfied)
    .map((dependency) => dependency.fromTaskId);
  const blocks = dependencies
    .filter((dependency) => dependency.fromTaskId === task.id)
    .map((dependency) => dependency.toTaskId);
  const dependencyLinks: TaskDependencyLink[] = [
    ...dependencies
      .filter((dependency) => dependency.toTaskId === task.id)
      .map((dependency) => ({
        direction: 'blockedBy' as const,
        taskId: dependency.fromTaskId,
        satisfied: dependency.satisfied,
      })),
    ...dependencies
      .filter((dependency) => dependency.fromTaskId === task.id)
      .map((dependency) => ({
        direction: 'blocks' as const,
        taskId: dependency.toTaskId,
        satisfied: dependency.satisfied,
      })),
  ];
  const events = task.events;
  const first = events[0] ?? null;
  const last = events[events.length - 1] ?? null;
  const recordedTimes = events.map((recorded) => recorded.created_at);
  let latestActivity: string | null = null;
  if (last) {
    const item = activityItem(last);
    latestActivity = item.detail ?? item.label;
  }
  return {
    id: task.id,
    title: task.title,
    status: task.status,
    waitReason: task.waitReason,
    stage: boardStageForStatus(task.status),
    waitReasonText: waitReasonText(task),
    blockedBy,
    blocks,
    dependencies: dependencyLinks,
    eventCount: events.length,
    firstSeq: first ? first.seq : null,
    lastSeq: last ? last.seq : null,
    firstCreatedAt: recordedTimes.length > 0 ? Math.min(...recordedTimes) : null,
    lastCreatedAt: recordedTimes.length > 0 ? Math.max(...recordedTimes) : null,
    latestActivity,
    eta: taskEtaDisplay({
      status: task.status,
      waitReason: task.waitReason,
      events: task.events,
      nextEligibleAt: task.nextEligibleAt,
    }),
  };
}

export function filterTasksByQuery(tasks: readonly FixtureTask[], query: string): FixtureTask[] {
  const needle = query.trim().toLowerCase();
  if (needle.length === 0) {
    return [...tasks];
  }
  return tasks.filter((task) => task.title.toLowerCase().includes(needle));
}

/** Rows in scenario task order after applying the shared search filter. */
export function buildTaskRows(scenario: FixtureScenario, query: string): TaskRow[] {
  return filterTasksByQuery(scenario.tasks, query).map((task) => buildTaskRow(scenario, task));
}

/** Board columns in fixed stage order; every row lands in exactly one column. */
export function buildBoardColumns(rows: readonly TaskRow[]): BoardColumn[] {
  return BOARD_STAGE_IDS.map((stage) => ({
    stage,
    label: BOARD_STAGE_LABELS[stage],
    rows: rows.filter((row) => row.stage === stage),
  }));
}

/**
 * Timeline rows ordered by the first recorded event timestamp and sequence
 * only; tasks without recorded events sort last in scenario order.
 */
export function buildTimelineRows(rows: readonly TaskRow[]): TaskRow[] {
  return rows
    .map((row, index) => ({ row, index }))
    .sort((left, right) => {
      const leftTime = left.row.firstCreatedAt ?? Number.POSITIVE_INFINITY;
      const rightTime = right.row.firstCreatedAt ?? Number.POSITIVE_INFINITY;
      if (leftTime !== rightTime) {
        return leftTime - rightTime;
      }
      const leftSeq = left.row.firstSeq ?? Number.POSITIVE_INFINITY;
      const rightSeq = right.row.firstSeq ?? Number.POSITIVE_INFINITY;
      if (leftSeq !== rightSeq) {
        return leftSeq - rightSeq;
      }
      return left.index - right.index;
    })
    .map((entry) => entry.row);
}

/* ---------- orchestrator views: dependency graph, agents and goals ---------- */

export const GRAPH_CYCLE_REASON = 'Recorded dependency cycle';
export const GOAL_STATE_IDS = ['failed', 'blocked', 'completed', 'in_progress'] as const;
export type GoalStateId = (typeof GOAL_STATE_IDS)[number];
export const GOAL_STATE_LABELS: Record<GoalStateId, string> = {
  failed: 'Failed',
  blocked: 'Blocked',
  completed: 'Completed',
  in_progress: 'In progress',
};

export interface GraphEdge {
  fromTaskId: string;
  toTaskId: string;
  satisfied: boolean;
}

export interface GraphLayer {
  depth: number;
  rows: TaskRow[];
}

export type DependencyGraph =
  | { kind: 'graph'; layers: GraphLayer[]; edges: GraphEdge[] }
  | { kind: 'cycle'; reason: typeof GRAPH_CYCLE_REASON };

/**
 * Deterministic dependency graph over the visible shared rows. Only recorded
 * `dependencies` whose endpoints are both visible become edges; no edge is
 * ever inferred. Layer depth is the longest recorded incoming path (roots at
 * depth 0) and a recorded cycle fails closed without layers or edges.
 */
export function buildDependencyGraph(
  scenario: FixtureScenario,
  rows: readonly TaskRow[],
): DependencyGraph {
  const visibleIds = new Set(rows.map((row) => row.id));
  const edges: GraphEdge[] = scenario.dependencies
    .filter(
      (dependency) => visibleIds.has(dependency.fromTaskId) && visibleIds.has(dependency.toTaskId),
    )
    .map((dependency) => ({
      fromTaskId: dependency.fromTaskId,
      toTaskId: dependency.toTaskId,
      satisfied: dependency.satisfied,
    }));
  const depth = new Map<string, number>();
  for (const row of rows) {
    depth.set(row.id, 0);
  }
  let changed = false;
  for (let pass = 0; pass <= rows.length; pass += 1) {
    changed = false;
    for (const edge of edges) {
      const from = depth.get(edge.fromTaskId) ?? 0;
      const to = depth.get(edge.toTaskId) ?? 0;
      if (from + 1 > to) {
        depth.set(edge.toTaskId, from + 1);
        changed = true;
      }
    }
    if (!changed) {
      break;
    }
    if (pass === rows.length) {
      return { kind: 'cycle', reason: GRAPH_CYCLE_REASON };
    }
  }
  const layers: GraphLayer[] = [];
  for (const row of rows) {
    const rowDepth = depth.get(row.id) ?? 0;
    const existing = layers.find((layer) => layer.depth === rowDepth);
    if (existing) {
      existing.rows.push(row);
    } else {
      layers.push({ depth: rowDepth, rows: [row] });
    }
  }
  layers.sort((left, right) => left.depth - right.depth);
  return { kind: 'graph', layers, edges };
}

export interface AgentRow {
  id: string;
  name: string;
  tasks: TaskRow[];
}

export interface AgentsView {
  agents: AgentRow[];
  unassigned: TaskRow[];
}

/** Read-only Agents view model over the scenario's recorded assignments. */
export function buildAgentsView(scenario: FixtureScenario, rows: readonly TaskRow[]): AgentsView {
  const agents: AgentRow[] = scenario.agents.map((agent) => ({
    id: agent.id,
    name: agent.name,
    tasks: rows.filter((row) => agent.taskIds.includes(row.id)),
  }));
  const assigned = new Set(scenario.agents.flatMap((agent) => agent.taskIds));
  return {
    agents,
    unassigned: rows.filter((row) => !assigned.has(row.id)),
  };
}

export interface GoalView {
  kicker: string;
  title: string;
  state: GoalStateId;
  stateLabel: string;
  taskCount: number;
  completedCount: number;
  blockedCount: number;
  rows: TaskRow[];
}

/**
 * Derived goal state over the scenario's recorded tasks. Precedence is fixed:
 * `failed` (any task status `failed`), `blocked` (any `blocked` status or
 * unsatisfied incoming recorded dependency), `completed` (every task
 * `completed`), otherwise `in_progress`. Search filtering only narrows the
 * displayed rows, never the derived state or counts.
 */
export function buildGoalView(scenario: FixtureScenario, rows: readonly TaskRow[]): GoalView {
  const allRows = buildTaskRows(scenario, '');
  const hasFailed = allRows.some((row) => row.status === 'failed');
  const hasBlocked = allRows.some((row) => row.status === 'blocked' || row.blockedBy.length > 0);
  const allCompleted = allRows.length > 0 && allRows.every((row) => row.status === 'completed');
  const state: GoalStateId = hasFailed
    ? 'failed'
    : hasBlocked
      ? 'blocked'
      : allCompleted
        ? 'completed'
        : 'in_progress';
  return {
    kicker: scenario.kicker,
    title: scenario.title,
    state,
    stateLabel: GOAL_STATE_LABELS[state],
    taskCount: allRows.length,
    completedCount: allRows.filter((row) => row.status === 'completed').length,
    blockedCount: allRows.filter((row) => row.status === 'blocked' || row.blockedBy.length > 0)
      .length,
    rows: [...rows],
  };
}
