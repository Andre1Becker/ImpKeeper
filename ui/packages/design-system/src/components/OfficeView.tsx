import type { EventEnvelope } from '../events';
import type { FixtureScenario } from '../fixtures';
import {
  OFFICE_PAYLOAD_INVALID,
  projectOffice,
  type OfficeDrink,
  type OfficeProjection,
  type OfficeSlotFact,
  type OfficeTaskFact,
  type OfficeWorker,
  type OfficeWorkerState,
} from '../office';

export interface OfficeViewProps {
  scenario: FixtureScenario;
  projectId: string;
  projectName: string;
  /** Replay-validated recorded project event stream of the active scenario. */
  events: EventEnvelope[];
  selectedTaskId: string | null;
  onSelectTask: (taskId: string) => void;
}

const WORKER_STATE_PRESENTATION: Record<OfficeWorkerState, { label: string; icon: string }> = {
  working: { label: 'Working', icon: 'ph-play' },
  waiting: { label: 'Waiting', icon: 'ph-hourglass' },
  blocked: { label: 'Blocked', icon: 'ph-warning-circle' },
  reconciling: { label: 'Reconciling', icon: 'ph-arrows-clockwise' },
};

const DRINK_LABELS: Record<OfficeDrink, string> = {
  coffee: 'Coffee',
  tea: 'Tea',
  water: 'Water',
  energy: 'Energy',
};

const ROLE_LABELS: Record<OfficeWorker['role'], string> = {
  lead: 'Lead',
  subagent: 'Subagent',
};

function OfficeWorkerCard({
  worker,
  selectedTaskId,
  onSelectTask,
}: {
  worker: OfficeWorker;
  selectedTaskId: string | null;
  onSelectTask: (taskId: string) => void;
}) {
  const state = WORKER_STATE_PRESENTATION[worker.state];
  return (
    <button
      type="button"
      className="sb-office-worker"
      data-testid={`office-worker-${worker.worker_id}`}
      aria-current={worker.task_id === selectedTaskId ? 'true' : undefined}
      onClick={() => onSelectTask(worker.task_id)}
    >
      <span className="sb-office-worker-head">
        <code className="sb-office-worker-id">{worker.worker_id}</code>
        <span className="sb-office-role">{ROLE_LABELS[worker.role]}</span>
      </span>
      <span className="sb-office-state" data-state={worker.state}>
        <span className={`ph ${state.icon}`} aria-hidden="true" />
        {state.label}
      </span>
      <span className="sb-office-bubble" data-testid={`office-bubble-${worker.worker_id}`}>
        <span className="ph ph-chat-circle" aria-hidden="true" />
        {worker.speech_bubble}
      </span>
      <span className="sb-office-tags">
        <span className="sb-office-laptop">
          <span className="ph ph-laptop" aria-hidden="true" />
          Laptop
        </span>
        <span className="sb-office-drink" data-drink={worker.drink}>
          <span className="ph ph-coffee" aria-hidden="true" />
          {DRINK_LABELS[worker.drink]}
        </span>
      </span>
      <span className="sb-office-task">
        Task <code>{worker.task_id}</code>
      </span>
    </button>
  );
}

function OfficeSeat({
  label,
  testId,
  occupant,
  selectedTaskId,
  onSelectTask,
}: {
  label: string;
  testId: string;
  occupant: OfficeWorker | null;
  selectedTaskId: string | null;
  onSelectTask: (taskId: string) => void;
}) {
  return (
    <div className="sb-office-desk" data-testid={testId}>
      <h4 className="sb-office-desk-label">{label}</h4>
      {occupant ? (
        <OfficeWorkerCard
          worker={occupant}
          selectedTaskId={selectedTaskId}
          onSelectTask={onSelectTask}
        />
      ) : (
        <p className="sb-empty sb-office-desk-empty">Empty desk</p>
      )}
    </div>
  );
}

function OfficeFloorView({
  projection,
  projectName,
  selectedTaskId,
  onSelectTask,
}: {
  projection: OfficeProjection;
  projectName: string;
  selectedTaskId: string | null;
  onSelectTask: (taskId: string) => void;
}) {
  const completedIds = projection.whiteboard.completed_task_ids;
  return (
    <>
      <p className="sb-office-floor" data-testid="office-floor">
        Floor · <code>{projection.floor.project_id}</code> · {projectName}
      </p>
      <div
        className="sb-office-ambient"
        data-testid="office-ambient"
        data-plant-motion={projection.ambient.plant_motion}
        data-window-motion={projection.ambient.window_motion}
      >
        <span className="sb-office-plant">
          <span className="ph ph-plant" aria-hidden="true" />
          Plant motion
        </span>
        <span className="sb-office-window">
          <span className="ph ph-sun" aria-hidden="true" />
          Window motion
        </span>
      </div>
      <p className="sb-muted-note sb-office-waiting-count" data-testid="office-waiting-count">
        Waiting off-screen: {projection.waiting_count}
      </p>
      <section className="sb-office-panel" aria-label="Permanent desks" data-testid="office-desks">
        <h4>Permanent desks</h4>
        <ul className="sb-office-desks">
          {projection.desks.map((desk) => (
            <li key={desk.index}>
              <OfficeSeat
                label={`Desk ${desk.index + 1}`}
                testId={`office-desk-${desk.index}`}
                occupant={desk.occupant}
                selectedTaskId={selectedTaskId}
                onSelectTask={onSelectTask}
              />
            </li>
          ))}
        </ul>
      </section>
      <section
        className="sb-office-panel"
        aria-label="Shared desk"
        data-testid="office-shared-desk"
      >
        <h4>Shared desk</h4>
        <ul className="sb-office-desks">
          {projection.shared_desk.seats.map((seat) => (
            <li key={seat.index}>
              <OfficeSeat
                label={`Shared seat ${seat.index + 1}`}
                testId={`office-shared-seat-${seat.index}`}
                occupant={seat.occupant}
                selectedTaskId={selectedTaskId}
                onSelectTask={onSelectTask}
              />
            </li>
          ))}
        </ul>
      </section>
      <section
        className="sb-office-panel"
        aria-label="Completed task whiteboard"
        data-testid="office-whiteboard"
      >
        <h4>Whiteboard · completed tasks ({completedIds.length})</h4>
        {completedIds.length === 0 ? (
          <p className="sb-empty">No completed tasks.</p>
        ) : (
          <ul className="sb-office-id-list">
            {completedIds.map((taskId) => (
              <li key={taskId}>
                <code>{taskId}</code>
              </li>
            ))}
          </ul>
        )}
      </section>
      <section
        className="sb-office-panel"
        aria-label="Verified deliveries"
        data-testid="office-deliveries"
      >
        <h4>Verified deliveries ({projection.deliveries.length})</h4>
        {projection.deliveries.length === 0 ? (
          <p className="sb-empty">No verified deliveries.</p>
        ) : (
          <ul className="sb-office-id-list">
            {projection.deliveries.map((delivery) => (
              <li key={`${delivery.task_id}-${delivery.slot}`}>
                <code>{delivery.task_id}</code> <code>{delivery.slot}</code>{' '}
                <span className="sb-office-receipts">{delivery.receipts} receipts</span>
              </li>
            ))}
          </ul>
        )}
      </section>
      <p className="sb-muted-note">
        Deterministic projection of recorded events and verified receipts · no simulation path
      </p>
    </>
  );
}

/**
 * Read-only project-scoped Activity office view (WP17, Round 17 Q237–Q240).
 * The view renders only the deterministic projection of the active scenario's
 * recorded WP01 events, recorded task facts and recorded delegation-slot
 * facts; it owns no achievement UI, no task control and no simulation path.
 */
export function OfficeView({
  scenario,
  projectId,
  projectName,
  events,
  selectedTaskId,
  onSelectTask,
}: OfficeViewProps) {
  const tasks: OfficeTaskFact[] = scenario.tasks.map((task) => ({
    task_id: task.id,
    status: task.status,
  }));
  const slots: OfficeSlotFact[] = scenario.officeSlots.map((slot) => ({
    task_id: slot.taskId,
    slot: slot.slot,
    state: slot.state,
    started_at: slot.startedAt,
    finished_at: slot.finishedAt,
    receipts: slot.receipts,
  }));
  // The replay client yields one validated page per task; merge them in
  // ascending recorded `seq` order so an interleaved project stream is not
  // rejected by the strictly-ascending projector (duplicates still fail).
  const orderedEvents = [...events].sort((left, right) => left.seq - right.seq);
  const projected = projectOffice({
    project_id: projectId,
    events: orderedEvents,
    tasks,
    slots,
  });
  return (
    <section
      className="sb-view-panel sb-office"
      aria-label="Activity office view"
      data-testid="task-view-office"
    >
      <div className="sb-section-head">
        <h3>Activity office</h3>
        <span className="sb-muted-note">Recorded events only · Read-only</span>
      </div>
      {!projected.ok ? (
        <div className="sb-card sb-card--resync" role="alert" data-testid="office-projection-error">
          <strong>{OFFICE_PAYLOAD_INVALID}</strong>
          <p>Recorded office facts failed validation; no office state is rendered.</p>
        </div>
      ) : (
        <OfficeFloorView
          projection={projected.value}
          projectName={projectName}
          selectedTaskId={selectedTaskId}
          onSelectTask={onSelectTask}
        />
      )}
    </section>
  );
}
