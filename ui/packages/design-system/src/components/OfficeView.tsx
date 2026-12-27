import { eventTypeLabel } from '../activity';
import type { ParseResult } from '../events';
import {
  OFFICE_DRINK_LABELS,
  OFFICE_PAYLOAD_INVALID,
  OFFICE_ROLE_LABELS,
  OFFICE_TOOL_NOT_RECORDED,
  OFFICE_WORKER_STATE_ICONS,
  OFFICE_WORKER_STATE_LABELS,
  type OfficeMotionState,
  type OfficeProjection,
  type OfficeReplayPoint,
  type OfficeWorker,
} from '../office';

export interface OfficeReplayControlState {
  /** Earlier recorded points of the active project's validated event stream. */
  points: OfficeReplayPoint[];
  /** Selected earlier recorded point; `null` is live (latest recorded). */
  activeSeq: number | null;
  onSelect: (seq: number | null) => void;
}

export interface OfficeMotionControlState {
  paused: boolean;
  reducedMotion: boolean;
  onToggle: () => void;
}

export interface OfficeViewProps {
  projection: ParseResult<OfficeProjection>;
  projectName: string;
  replay: OfficeReplayControlState;
  motion: OfficeMotionControlState;
  selectedTaskId: string | null;
  selectedWorkerId: string | null;
  onSelectWorker: (worker: OfficeWorker) => void;
}

function OfficeWorkerCard({
  worker,
  selectedTaskId,
  selectedWorkerId,
  onSelectWorker,
}: {
  worker: OfficeWorker;
  selectedTaskId: string | null;
  selectedWorkerId: string | null;
  onSelectWorker: (worker: OfficeWorker) => void;
}) {
  const current =
    worker.task_id === selectedTaskId &&
    (selectedWorkerId === null || worker.worker_id === selectedWorkerId);
  return (
    <button
      type="button"
      className="sb-office-worker"
      data-testid={`office-worker-${worker.worker_id}`}
      aria-current={current ? 'true' : undefined}
      onClick={() => onSelectWorker(worker)}
    >
      <span className="sb-office-worker-head">
        <code className="sb-office-worker-id">{worker.worker_id}</code>
        <span className="sb-office-role">{OFFICE_ROLE_LABELS[worker.role]}</span>
      </span>
      <span className="sb-office-state" data-state={worker.state}>
        <span className={`ph ${OFFICE_WORKER_STATE_ICONS[worker.state]}`} aria-hidden="true" />
        {OFFICE_WORKER_STATE_LABELS[worker.state]}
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
          {OFFICE_DRINK_LABELS[worker.drink]}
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
  selectedWorkerId,
  onSelectWorker,
}: {
  label: string;
  testId: string;
  occupant: OfficeWorker | null;
  selectedTaskId: string | null;
  selectedWorkerId: string | null;
  onSelectWorker: (worker: OfficeWorker) => void;
}) {
  return (
    <div className="sb-office-desk" data-testid={testId}>
      <h4 className="sb-office-desk-label">{label}</h4>
      {occupant ? (
        <OfficeWorkerCard
          worker={occupant}
          selectedTaskId={selectedTaskId}
          selectedWorkerId={selectedWorkerId}
          onSelectWorker={onSelectWorker}
        />
      ) : (
        <p className="sb-empty sb-office-desk-empty">Empty desk</p>
      )}
    </div>
  );
}

function OfficeControls({
  replay,
  motion,
}: {
  replay: OfficeReplayControlState;
  motion: OfficeMotionControlState;
}) {
  const motionState: OfficeMotionState = motion.paused ? 'paused' : 'running';
  return (
    <div
      className="sb-office-controls"
      role="group"
      aria-label="Office view controls"
      data-testid="office-controls"
    >
      <div className="sb-office-control-row">
        <button
          type="button"
          className="sb-ghost-btn sb-office-motion-toggle"
          data-testid="office-motion-toggle"
          data-office-control="motion"
          disabled={motion.reducedMotion}
          onClick={motion.onToggle}
        >
          <span className={`ph ${motion.paused ? 'ph-play' : 'ph-pause'}`} aria-hidden="true" />
          {motion.paused ? 'Resume motion' : 'Pause motion'}
        </button>
        <p
          className="sb-muted-note sb-office-motion-state"
          data-testid="office-motion-state"
          data-office-motion={motionState}
        >
          {motion.reducedMotion
            ? 'Office motion: paused · reduced motion active'
            : motion.paused
              ? 'Office motion: paused'
              : 'Office motion: running'}
        </p>
      </div>
      <div className="sb-office-control-row">
        <label className="sb-field-label" htmlFor="office-replay-point">
          Recorded point
        </label>
        <select
          id="office-replay-point"
          className="sb-input sb-office-replay-select"
          data-testid="office-replay-point"
          data-office-control="replay"
          value={replay.activeSeq === null ? 'live' : String(replay.activeSeq)}
          disabled={replay.points.length === 0}
          onChange={(event) => {
            const value = event.target.value;
            replay.onSelect(value === 'live' ? null : Number(value));
          }}
        >
          <option value="live">Live · latest recorded</option>
          {replay.points.map((point) => (
            <option key={point.seq} value={String(point.seq)}>
              {`seq ${point.seq} · ${eventTypeLabel(point.type)} · ${point.task_id}`}
            </option>
          ))}
        </select>
        <button
          type="button"
          className="sb-ghost-btn sb-office-jump-live"
          data-testid="office-jump-live"
          data-office-control="jump-live"
          disabled={replay.activeSeq === null}
          onClick={() => replay.onSelect(null)}
        >
          <span className="ph ph-broadcast" aria-hidden="true" />
          Jump to live
        </button>
      </div>
      <p className="sb-muted-note sb-office-replay-status" data-testid="office-replay-status">
        {replay.activeSeq === null
          ? 'Live · latest recorded point'
          : `Replaying recorded point seq ${replay.activeSeq} · read-only view`}
      </p>
      <p className="sb-muted-note">
        View-only controls · no task is paused, stopped, steered or changed.
      </p>
    </div>
  );
}

function OfficeFloorView({
  projection,
  projectName,
  selectedTaskId,
  selectedWorkerId,
  onSelectWorker,
}: {
  projection: OfficeProjection;
  projectName: string;
  selectedTaskId: string | null;
  selectedWorkerId: string | null;
  onSelectWorker: (worker: OfficeWorker) => void;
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
                selectedWorkerId={selectedWorkerId}
                onSelectWorker={onSelectWorker}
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
                selectedWorkerId={selectedWorkerId}
                onSelectWorker={onSelectWorker}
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
 * Read-only project-scoped Activity office view (WP17, Round 17 Q231–Q243).
 * Renders the deterministic projection of the active scenario's recorded
 * facts, view-only motion and recorded-point replay controls, and worker
 * selection into the shared inspector. It owns no task control, achievement
 * UI or simulation path: office controls only change presentation state.
 */
export function OfficeView({
  projection,
  projectName,
  replay,
  motion,
  selectedTaskId,
  selectedWorkerId,
  onSelectWorker,
}: OfficeViewProps) {
  return (
    <section
      className="sb-view-panel sb-office"
      aria-label="Activity office view"
      data-testid="task-view-office"
      data-office-motion={motion.paused ? 'paused' : 'running'}
    >
      <div className="sb-section-head">
        <h3>Activity office</h3>
        <span className="sb-muted-note">Recorded events only · Read-only</span>
      </div>
      {!projection.ok ? (
        <div className="sb-card sb-card--resync" role="alert" data-testid="office-projection-error">
          <strong>{OFFICE_PAYLOAD_INVALID}</strong>
          <p>Recorded office facts failed validation; no office state is rendered.</p>
        </div>
      ) : (
        <>
          <OfficeControls replay={replay} motion={motion} />
          <OfficeFloorView
            projection={projection.value}
            projectName={projectName}
            selectedTaskId={selectedTaskId}
            selectedWorkerId={selectedWorkerId}
            onSelectWorker={onSelectWorker}
          />
        </>
      )}
    </section>
  );
}

export interface OfficeWorkerSectionProps {
  worker: OfficeWorker | null;
  workerSelected: boolean;
  projectionOk: boolean;
  /** Recorded ETA of the worker's own scope, already formatted; see `officeEtaText`. */
  etaText: string;
}

/**
 * Shared-inspector detail for the selected office worker: role, status,
 * activity and an explicit `Not recorded` tool state (the accepted projection
 * contract carries no tool name). View-only; no task control.
 */
export function OfficeWorkerSection({
  worker,
  workerSelected,
  projectionOk,
  etaText,
}: OfficeWorkerSectionProps) {
  return (
    <section
      className="sb-inspector-section"
      aria-label="Office worker"
      data-testid="office-worker-detail"
    >
      <h3>Office worker</h3>
      {!projectionOk ? (
        <p className="sb-empty">Office projection unavailable.</p>
      ) : worker ? (
        <>
          <dl className="sb-worker-facts">
            <dt>Worker</dt>
            <dd className="sb-worker-fact">
              <code>{worker.worker_id}</code>
            </dd>
            <dt>Role</dt>
            <dd className="sb-worker-fact">{OFFICE_ROLE_LABELS[worker.role]}</dd>
            <dt>Status</dt>
            <dd className="sb-worker-fact">
              <span className="sb-office-state" data-state={worker.state}>
                <span
                  className={`ph ${OFFICE_WORKER_STATE_ICONS[worker.state]}`}
                  aria-hidden="true"
                />
                {OFFICE_WORKER_STATE_LABELS[worker.state]}
              </span>
            </dd>
            <dt>Activity</dt>
            <dd className="sb-worker-fact" data-testid="office-worker-detail-activity">
              {worker.speech_bubble}
            </dd>
            <dt>Tool</dt>
            <dd className="sb-worker-fact" data-testid="office-worker-detail-tool">
              {OFFICE_TOOL_NOT_RECORDED}
            </dd>
            <dt>{worker.slot === null ? 'Task ETA' : 'Slot ETA'}</dt>
            <dd className="sb-worker-fact" data-testid="office-worker-detail-eta">
              {etaText}
            </dd>
            <dt>Seat</dt>
            <dd className="sb-worker-fact">
              {worker.seat.pool === 'shared'
                ? `Shared seat ${worker.seat.index + 1}`
                : `Desk ${worker.seat.index + 1}`}
            </dd>
          </dl>
          <p className="sb-muted-note">
            View-only office detail · the recorded projection carries no tool name.
          </p>
        </>
      ) : workerSelected ? (
        <p className="sb-empty">Selected worker is not present at this recorded point.</p>
      ) : (
        <p className="sb-empty">
          Select a seated worker in the Office view to inspect role, status, activity and tool.
        </p>
      )}
    </section>
  );
}
