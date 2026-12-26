/** Bounded task list of the live view; selection is owned by the workspace. */

import { waitReasonLabel } from '../events';
import { formatLiveTimestamp, type LiveTaskList, type LiveTaskSummary } from '../live';
import { StatusPill } from './StatusPill';

/** The service resumes an approval wait itself once the approval is granted. */
function resumeLabel(task: LiveTaskSummary): string {
  if (task.status === 'waiting' && task.wait_reason === 'approval') return 'Resumes when approved';
  return task.resume_policy === 'auto' ? 'Auto resume' : 'Manual resume';
}

function taskMeta(task: LiveTaskSummary): string[] {
  const parts = [
    `Step ${task.step}`,
    `Version ${task.version}`,
    `Attempt ${task.attempt}`,
    resumeLabel(task),
    `Updated ${formatLiveTimestamp(task.updated_at)}`,
  ];
  if (task.wait_reason !== null) {
    const reason = waitReasonLabel(task.wait_reason);
    parts.push(`Wait reason: ${reason ?? 'Unknown wait reason'}`);
  }
  if (task.next_eligible_at !== null) {
    parts.push(`Next eligible ${formatLiveTimestamp(task.next_eligible_at)}`);
  }
  return parts;
}

export interface LiveTaskListSectionProps {
  taskList: LiveTaskList | null;
  selectedTaskId: string | null;
  onSelect: (taskId: string) => void;
}

export function LiveTaskListSection({
  taskList,
  selectedTaskId,
  onSelect,
}: LiveTaskListSectionProps) {
  return (
    <section className="sb-live-card" aria-label="Live task list">
      <h2>Tasks</h2>
      {taskList === null ? (
        <p className="sb-live-empty" data-testid="live-task-list-empty">
          No task list loaded.
        </p>
      ) : taskList.tasks.length === 0 ? (
        <p className="sb-live-empty" data-testid="live-task-list-empty">
          No tasks in this project.
        </p>
      ) : (
        <ul className="sb-live-tasks" data-testid="live-task-list" aria-label="Tasks" tabIndex={0}>
          {taskList.tasks.map((task) => {
            const selected = task.task_id === selectedTaskId;
            return (
              <li key={task.task_id}>
                <button
                  type="button"
                  className={`sb-live-task${selected ? ' sb-live-task--selected' : ''}`}
                  data-testid={`live-task-${task.task_id}`}
                  aria-pressed={selected}
                  aria-current={selected ? 'true' : undefined}
                  onClick={() => onSelect(task.task_id)}
                >
                  <span className="sb-live-task-head">
                    <code className="sb-live-task-id">{task.task_id}</code>
                    <StatusPill status={task.status} waitReason={task.wait_reason} />
                  </span>
                  <span className="sb-live-task-meta">{taskMeta(task).join(' · ')}</span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
      {taskList?.truncated ? (
        <p className="sb-live-hint" data-testid="live-task-list-truncated">
          The list is capped at 256 tasks; older tasks are not shown.
        </p>
      ) : null}
    </section>
  );
}
