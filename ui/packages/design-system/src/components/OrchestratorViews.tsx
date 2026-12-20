import { StatusPill } from './StatusPill';
import type { FixtureScenario } from '../fixtures';
import {
  buildAgentsView,
  buildDependencyGraph,
  buildGoalView,
  GRAPH_CYCLE_REASON,
  type GoalStateId,
  type TaskRow,
} from '../views';

export interface OrchestratorViewProps {
  scenario: FixtureScenario;
  rows: TaskRow[];
  selectedTaskId: string | null;
  onSelectTask: (taskId: string) => void;
}

const GOAL_STATE_ICONS: Record<GoalStateId, string> = {
  failed: 'ph-x-circle',
  blocked: 'ph-warning-circle',
  completed: 'ph-check-circle',
  in_progress: 'ph-circle',
};

function rowMetaText(row: TaskRow): string | null {
  const parts: string[] = [];
  if (row.waitReason !== null) {
    parts.push(`Wait reason: ${row.waitReasonText}`);
  }
  if (row.blockedBy.length > 0) {
    parts.push(`Blocked by ${row.blockedBy.join(', ')}`);
  }
  return parts.length > 0 ? parts.join(' · ') : null;
}

function TaskRowButton({
  row,
  testId,
  selectedTaskId,
  onSelectTask,
}: {
  row: TaskRow;
  testId: string;
  selectedTaskId: string | null;
  onSelectTask: (taskId: string) => void;
}) {
  const meta = rowMetaText(row);
  return (
    <button
      type="button"
      className="sb-view-row"
      data-testid={testId}
      aria-current={row.id === selectedTaskId ? 'true' : undefined}
      onClick={() => onSelectTask(row.id)}
    >
      <span className="sb-view-row-head">
        <span
          className="sb-task-title"
          data-view-morph-anchor={row.id === selectedTaskId ? row.id : undefined}
        >
          {row.title}
        </span>
        <StatusPill status={row.status} waitReason={row.waitReason} />
      </span>
      {meta ? <span className="sb-muted-note sb-view-row-meta">{meta}</span> : null}
    </button>
  );
}

/**
 * Graph view: deterministic dependency layers over recorded dependencies only.
 * A recorded dependency cycle fails closed without layers or dependency edges.
 */
export function GraphTaskView({
  scenario,
  rows,
  selectedTaskId,
  onSelectTask,
}: OrchestratorViewProps) {
  const graph = buildDependencyGraph(scenario, rows);
  return (
    <section className="sb-view-panel" aria-label="Task graph view" data-testid="task-view-graph">
      <div className="sb-section-head">
        <h3>Dependency graph</h3>
        <span className="sb-muted-note">Recorded dependencies only</span>
      </div>
      {rows.length === 0 ? (
        <p className="sb-empty">No matching tasks.</p>
      ) : graph.kind === 'cycle' ? (
        <div className="sb-card sb-card--resync" role="alert" data-testid="graph-cycle">
          <strong>{GRAPH_CYCLE_REASON}</strong>
          <p>
            The recorded dependency graph contains a cycle; no layers or dependency edges are
            rendered.
          </p>
        </div>
      ) : (
        <>
          <div className="sb-graph-layers" data-testid="graph-layers">
            {graph.layers.map((layer) => (
              <section
                key={layer.depth}
                className="sb-graph-layer"
                aria-label={`Dependency layer ${layer.depth}`}
                data-testid={`graph-layer-${layer.depth}`}
              >
                <h4>
                  Layer {layer.depth} ({layer.rows.length})
                </h4>
                <ul className="sb-view-list">
                  {layer.rows.map((row) => (
                    <li key={row.id}>
                      <TaskRowButton
                        row={row}
                        testId={`graph-node-${row.id}`}
                        selectedTaskId={selectedTaskId}
                        onSelectTask={onSelectTask}
                      />
                    </li>
                  ))}
                </ul>
              </section>
            ))}
          </div>
          <section
            className="sb-graph-edges"
            aria-label="Recorded dependencies"
            data-testid="graph-edges"
          >
            <h4>Recorded dependencies ({graph.edges.length})</h4>
            {graph.edges.length === 0 ? (
              <p className="sb-empty">No recorded dependencies.</p>
            ) : (
              <ul className="sb-graph-edge-list">
                {graph.edges.map((edge, index) => (
                  <li
                    key={`${edge.fromTaskId}-${edge.toTaskId}-${index}`}
                    data-testid={`graph-edge-${index}`}
                  >
                    <button
                      type="button"
                      className="sb-graph-endpoint"
                      data-testid={`graph-edge-from-${index}`}
                      aria-current={edge.fromTaskId === selectedTaskId ? 'true' : undefined}
                      onClick={() => onSelectTask(edge.fromTaskId)}
                    >
                      <code>{edge.fromTaskId}</code>
                    </button>
                    <span className="sb-graph-arrow" aria-hidden="true">
                      →
                    </span>
                    <span className="sb-sr-only">blocks</span>
                    <button
                      type="button"
                      className="sb-graph-endpoint"
                      data-testid={`graph-edge-to-${index}`}
                      aria-current={edge.toTaskId === selectedTaskId ? 'true' : undefined}
                      onClick={() => onSelectTask(edge.toTaskId)}
                    >
                      <code>{edge.toTaskId}</code>
                    </button>
                    <span className="sb-dep-state" data-satisfied={edge.satisfied}>
                      <span
                        className={`ph ${edge.satisfied ? 'ph-check-circle' : 'ph-warning-circle'}`}
                        aria-hidden="true"
                      />
                      {edge.satisfied ? 'Satisfied' : 'Blocked'}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </>
      )}
    </section>
  );
}

/** Agents view: recorded fixture agent assignments with an Unassigned group. */
export function AgentsTaskView({
  scenario,
  rows,
  selectedTaskId,
  onSelectTask,
}: OrchestratorViewProps) {
  const view = buildAgentsView(scenario, rows);
  return (
    <section className="sb-view-panel" aria-label="Task agents view" data-testid="task-view-agents">
      <div className="sb-section-head">
        <h3>Agents</h3>
        <span className="sb-muted-note">Recorded assignment · read-only</span>
      </div>
      {view.agents.length === 0 ? (
        <p className="sb-empty" data-testid="agents-empty">
          No recorded agent assignments.
        </p>
      ) : rows.length === 0 ? (
        <p className="sb-empty">No matching tasks.</p>
      ) : (
        <>
          {view.agents.map((agent) => (
            <section
              key={agent.id}
              className="sb-agent"
              aria-label={`Agent ${agent.name}`}
              data-testid={`agent-${agent.id}`}
            >
              <div className="sb-agent-head">
                <h4>{agent.name}</h4>
                <code className="sb-task-id">{agent.id}</code>
              </div>
              {agent.tasks.length === 0 ? (
                <p className="sb-empty">No matching tasks.</p>
              ) : (
                <ul className="sb-view-list">
                  {agent.tasks.map((row) => (
                    <li key={row.id}>
                      <TaskRowButton
                        row={row}
                        testId={`agent-task-${agent.id}-${row.id}`}
                        selectedTaskId={selectedTaskId}
                        onSelectTask={onSelectTask}
                      />
                    </li>
                  ))}
                </ul>
              )}
            </section>
          ))}
          <section
            className="sb-agent"
            aria-label="Unassigned tasks"
            data-testid="agent-unassigned"
          >
            <h4>Unassigned tasks ({view.unassigned.length})</h4>
            {view.unassigned.length === 0 ? (
              <p className="sb-empty">No unassigned tasks.</p>
            ) : (
              <ul className="sb-view-list">
                {view.unassigned.map((row) => (
                  <li key={row.id}>
                    <TaskRowButton
                      row={row}
                      testId={`agent-unassigned-${row.id}`}
                      selectedTaskId={selectedTaskId}
                      onSelectTask={onSelectTask}
                    />
                  </li>
                ))}
              </ul>
            )}
          </section>
        </>
      )}
    </section>
  );
}

/** Goals view: scenario goal with a derived state over recorded tasks only. */
export function GoalsTaskView({
  scenario,
  rows,
  selectedTaskId,
  onSelectTask,
}: OrchestratorViewProps) {
  const goal = buildGoalView(scenario, rows);
  return (
    <section className="sb-view-panel" aria-label="Goal view" data-testid="task-view-goals">
      <div className="sb-goal-head">
        <p className="sb-conv-kicker">{goal.kicker}</p>
        <h3 data-testid="goal-title">{goal.title}</h3>
      </div>
      <p className="sb-goal-state" data-testid="goal-state" data-state={goal.state}>
        <span className={`ph ${GOAL_STATE_ICONS[goal.state]}`} aria-hidden="true" />
        <span>{goal.stateLabel}</span>
      </p>
      <p className="sb-muted-note" data-testid="goal-counts">
        {goal.taskCount} tasks · {goal.completedCount} completed · {goal.blockedCount} blocked
      </p>
      <p className="sb-muted-note">
        Goal state derives from recorded task statuses and dependencies only.
      </p>
      {goal.rows.length === 0 ? (
        <p className="sb-empty">No matching tasks.</p>
      ) : (
        <ul className="sb-view-list">
          {goal.rows.map((row) => (
            <li key={row.id}>
              <TaskRowButton
                row={row}
                testId={`goal-task-${row.id}`}
                selectedTaskId={selectedTaskId}
                onSelectTask={onSelectTask}
              />
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
