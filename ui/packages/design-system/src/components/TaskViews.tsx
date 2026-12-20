import type { EtaRenderContext } from '../eta';
import {
  buildBoardColumns,
  buildTimelineRows,
  recordedSpanText,
  TASK_VIEW_IDS,
  TASK_VIEW_LABELS,
  TASK_VIEW_SWITCHER_LABEL,
  type TaskRow,
  type TaskViewId,
} from '../views';
import { EtaLine } from './Eta';
import { StatusPill } from './StatusPill';

export interface TaskViewListProps {
  rows: TaskRow[];
  etaContext: EtaRenderContext;
  selectedTaskId: string | null;
  onSelectTask: (taskId: string) => void;
}

export interface TaskViewSwitcherProps {
  view: TaskViewId;
  onChange: (view: TaskViewId) => void;
}

/**
 * Read-only view switcher over the shared Workbench centre views. Selecting a
 * view changes presentation state only and never enables an action.
 */
export function TaskViewSwitcher({ view, onChange }: TaskViewSwitcherProps) {
  return (
    <div className="sb-seg sb-view-switch" role="group" aria-label={TASK_VIEW_SWITCHER_LABEL}>
      {TASK_VIEW_IDS.map((id) => (
        <button
          key={id}
          type="button"
          data-testid={`view-${id}`}
          aria-pressed={view === id}
          onClick={() => onChange(id)}
        >
          {TASK_VIEW_LABELS[id]}
        </button>
      ))}
    </div>
  );
}

function taskMetaText(row: TaskRow): string | null {
  const parts: string[] = [];
  if (row.waitReason !== null) {
    parts.push(`Wait reason: ${row.waitReasonText}`);
  }
  if (row.blockedBy.length > 0) {
    parts.push(`Blocked by ${row.blockedBy.join(', ')}`);
  }
  return parts.length > 0 ? parts.join(' · ') : null;
}

/** List view: one shared row per scenario task in scenario order. */
export function ListTaskView({
  rows,
  etaContext,
  selectedTaskId,
  onSelectTask,
}: TaskViewListProps) {
  return (
    <section className="sb-view-panel" aria-label="Task list view" data-testid="task-view-list">
      <div className="sb-section-head">
        <h3>Tasks ({rows.length})</h3>
        <span className="sb-muted-note">Same fixture scenario</span>
      </div>
      {rows.length === 0 ? (
        <p className="sb-empty">No matching tasks.</p>
      ) : (
        <ul className="sb-view-list">
          {rows.map((row) => (
            <li key={row.id}>
              <button
                type="button"
                className="sb-view-row"
                data-testid={`list-task-${row.id}`}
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
                <EtaLine row={row} context={etaContext} />
                {taskMetaText(row) ? (
                  <span className="sb-muted-note sb-view-row-meta">{taskMetaText(row)}</span>
                ) : null}
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** Board view: fixed stage columns over all 16 known statuses plus unknown. */
export function BoardTaskView({
  rows,
  etaContext,
  selectedTaskId,
  onSelectTask,
}: TaskViewListProps) {
  const columns = buildBoardColumns(rows);
  return (
    <section className="sb-view-panel" aria-label="Task board view" data-testid="task-view-board">
      {rows.length === 0 ? (
        <p className="sb-empty">No matching tasks.</p>
      ) : (
        <div className="sb-board">
          {columns.map((column) => (
            <section
              key={column.stage}
              className="sb-board-col"
              data-testid={`board-col-${column.stage}`}
              aria-label={`${column.label} tasks`}
            >
              <h3>
                {column.label} ({column.rows.length})
              </h3>
              {column.rows.length === 0 ? (
                <p className="sb-empty">No tasks.</p>
              ) : (
                <ul className="sb-board-cards">
                  {column.rows.map((row) => (
                    <li key={row.id}>
                      <button
                        type="button"
                        className="sb-view-row"
                        data-testid={`board-task-${row.id}`}
                        aria-current={row.id === selectedTaskId ? 'true' : undefined}
                        onClick={() => onSelectTask(row.id)}
                      >
                        <span
                          className="sb-task-title"
                          data-view-morph-anchor={row.id === selectedTaskId ? row.id : undefined}
                        >
                          {row.title}
                        </span>
                        <StatusPill status={row.status} waitReason={row.waitReason} />
                        <EtaLine row={row} context={etaContext} />
                        {taskMetaText(row) ? (
                          <span className="sb-muted-note sb-view-row-meta">
                            {taskMetaText(row)}
                          </span>
                        ) : null}
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </section>
          ))}
        </div>
      )}
    </section>
  );
}

/** Timeline view: tasks ordered by recorded event timestamps and sequences only. */
export function TimelineTaskView({
  rows,
  etaContext,
  selectedTaskId,
  onSelectTask,
}: TaskViewListProps) {
  const ordered = buildTimelineRows(rows);
  return (
    <section
      className="sb-view-panel"
      aria-label="Task timeline view"
      data-testid="task-view-timeline"
    >
      {ordered.length === 0 ? (
        <p className="sb-empty">No matching tasks.</p>
      ) : (
        <ol className="sb-timeline">
          {ordered.map((row) => (
            <li key={row.id}>
              <button
                type="button"
                className="sb-view-row sb-timeline-item"
                data-testid={`timeline-task-${row.id}`}
                aria-current={row.id === selectedTaskId ? 'true' : undefined}
                onClick={() => onSelectTask(row.id)}
              >
                <span className="sb-timeline-span">{recordedSpanText(row)}</span>
                <span className="sb-view-row-head">
                  <span
                    className="sb-task-title"
                    data-view-morph-anchor={row.id === selectedTaskId ? row.id : undefined}
                  >
                    {row.title}
                  </span>
                  <StatusPill status={row.status} waitReason={row.waitReason} />
                </span>
                <span className="sb-timeline-latest">
                  {row.latestActivity
                    ? `Latest recorded activity: ${row.latestActivity}`
                    : 'No recorded activity'}
                </span>
                <EtaLine row={row} context={etaContext} />
                {taskMetaText(row) ? (
                  <span className="sb-muted-note sb-view-row-meta">{taskMetaText(row)}</span>
                ) : null}
              </button>
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

/** Shared inspector task detail for the selected task; read-only and recorded data only. */
export function TaskDetailSection({
  row,
  resync = false,
}: {
  row: TaskRow | null;
  resync?: boolean;
}) {
  return (
    <section className="sb-inspector-section" aria-label="Task details" data-testid="task-detail">
      <h3>Task details</h3>
      {row === null ? (
        <p className="sb-empty">No task selected.</p>
      ) : (
        <>
          <strong className="sb-task-detail-title">{row.title}</strong>
          <code className="sb-task-id">{row.id}</code>
          <div className="sb-field-row">
            <StatusPill status={row.status} waitReason={row.waitReason} />
          </div>
          <p className="sb-muted-note">Wait reason: {row.waitReasonText}</p>
          {resync ? (
            <p className="sb-muted-note" data-testid="task-detail-resync">
              Recorded events and activity are not rendered while resync is required.
            </p>
          ) : (
            <>
              <p className="sb-muted-note" data-testid="task-recorded-span">
                {row.eventCount} recorded events · {recordedSpanText(row)}
              </p>
              <p className="sb-muted-note">
                Latest recorded activity: {row.latestActivity ?? 'None'}
              </p>
            </>
          )}
          <div className="sb-task-deps">
            <p className="sb-field-label">Task dependencies</p>
            {row.dependencies.length === 0 ? (
              <p className="sb-empty">No dependencies for this task.</p>
            ) : (
              <ul className="sb-dep-list" data-testid="task-dependencies">
                {row.dependencies.map((dependency, index) => (
                  <li key={`${dependency.direction}-${dependency.taskId}-${index}`}>
                    <span>
                      {dependency.direction === 'blockedBy' ? 'Blocked by' : 'Blocks'}{' '}
                      <code>{dependency.taskId}</code>
                    </span>
                    <span className="sb-dep-state" data-satisfied={dependency.satisfied}>
                      <span
                        className={`ph ${
                          dependency.satisfied ? 'ph-check-circle' : 'ph-warning-circle'
                        }`}
                        aria-hidden="true"
                      />
                      {dependency.satisfied ? 'Satisfied' : 'Blocked'}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </>
      )}
    </section>
  );
}
