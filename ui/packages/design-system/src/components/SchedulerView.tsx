import { formatRecordedUtc } from '../views';
import {
  SCHEDULER_MAX_FIRINGS,
  SCHEDULER_MAX_TRIGGERS,
  buildSchedulerView,
  parseSchedulerReadModel,
  type SchedulerTriggerView,
  type SchedulerView as SchedulerViewModel,
} from '../scheduler-view';

function SchedulerTriggerCard({ trigger }: { trigger: SchedulerTriggerView }) {
  return (
    <li
      className="sb-sc-trigger"
      data-testid={`scheduler-trigger-${trigger.triggerId}`}
      data-trigger={trigger.triggerId}
    >
      <h5 className="sb-sc-trigger-heading">
        <span className="sb-task-title">{trigger.triggerId}</span>
      </h5>
      <div className="sb-sc-pill-row">
        <span
          className="sb-sc-pill"
          data-testid={`scheduler-trigger-state-${trigger.triggerId}`}
          data-state={trigger.state}
        >
          <span className={`ph ${trigger.stateIcon}`} aria-hidden="true" />
          {trigger.stateLabel}
        </span>
        <span
          className="sb-sc-pill"
          data-testid={`scheduler-trigger-kind-${trigger.triggerId}`}
          data-kind={trigger.kind}
        >
          <span className={`ph ${trigger.kindIcon}`} aria-hidden="true" />
          {trigger.kindLabel}
        </span>
      </div>
      <dl className="sb-sc-facts">
        <div>
          <dt>Missed policy</dt>
          <dd data-testid={`scheduler-trigger-missed-policy-${trigger.triggerId}`}>
            {trigger.missedPolicyLabel}
          </dd>
        </div>
        <div>
          <dt>Time zone</dt>
          <dd data-testid={`scheduler-trigger-timezone-${trigger.triggerId}`}>
            {trigger.timezone}
          </dd>
        </div>
        <div>
          <dt>Local date</dt>
          <dd data-testid={`scheduler-trigger-local-date-${trigger.triggerId}`}>
            {trigger.localDateText}
          </dd>
        </div>
        <div>
          <dt>Local time</dt>
          <dd data-testid={`scheduler-trigger-local-time-${trigger.triggerId}`}>
            {trigger.localTimeText}
          </dd>
        </div>
        <div>
          <dt>Interval seconds</dt>
          <dd data-testid={`scheduler-trigger-interval-${trigger.triggerId}`}>
            {trigger.intervalText}
          </dd>
        </div>
        <div>
          <dt>Window minutes</dt>
          <dd data-testid={`scheduler-trigger-window-${trigger.triggerId}`}>
            {trigger.windowText}
          </dd>
        </div>
        <div>
          <dt>Deadline seconds</dt>
          <dd data-testid={`scheduler-trigger-deadline-${trigger.triggerId}`}>
            {trigger.deadlineText}
          </dd>
        </div>
        <div>
          <dt>Budget total tokens</dt>
          <dd data-testid={`scheduler-trigger-budget-total-${trigger.triggerId}`}>
            {trigger.budgetTotalText}
          </dd>
        </div>
        <div>
          <dt>Budget tokens per firing</dt>
          <dd data-testid={`scheduler-trigger-budget-per-firing-${trigger.triggerId}`}>
            {trigger.budgetPerFiringText}
          </dd>
        </div>
        <div>
          <dt>Budget tokens spent</dt>
          <dd data-testid={`scheduler-trigger-budget-spent-${trigger.triggerId}`}>
            {trigger.budgetSpentText}
          </dd>
        </div>
        <div>
          <dt>Version</dt>
          <dd data-testid={`scheduler-trigger-version-${trigger.triggerId}`}>{trigger.version}</dd>
        </div>
        <div>
          <dt>Actor</dt>
          <dd data-testid={`scheduler-trigger-actor-${trigger.triggerId}`}>{trigger.actorText}</dd>
        </div>
        <div>
          <dt>Created</dt>
          <dd data-testid={`scheduler-trigger-created-${trigger.triggerId}`}>
            {trigger.createdText}
          </dd>
        </div>
        <div>
          <dt>Updated</dt>
          <dd data-testid={`scheduler-trigger-updated-${trigger.triggerId}`}>
            {trigger.updatedText}
          </dd>
        </div>
        <div>
          <dt>Last processed slot</dt>
          <dd data-testid={`scheduler-trigger-last-slot-${trigger.triggerId}`}>
            {trigger.lastSlotText}
          </dd>
        </div>
      </dl>

      <section
        className="sb-sc-plan"
        aria-label={`Dry-run plan for ${trigger.triggerId}`}
        data-testid={`scheduler-trigger-plan-${trigger.triggerId}`}
      >
        <h5>Dry-run plan</h5>
        <p className="sb-sc-line">
          <span
            className="sb-sc-pill"
            data-testid={`scheduler-plan-outcome-${trigger.triggerId}`}
            data-outcome={trigger.plan.outcome}
          >
            <span className={`ph ${trigger.plan.outcomeIcon}`} aria-hidden="true" />
            {trigger.plan.outcomeLabel}
          </span>
        </p>
        <p
          className="sb-muted-note"
          data-testid={`scheduler-plan-scheduled-slot-${trigger.triggerId}`}
        >
          Scheduled slot: {trigger.plan.scheduledSlotText}
        </p>
        <p className="sb-muted-note" data-testid={`scheduler-plan-due-slots-${trigger.triggerId}`}>
          {trigger.plan.dueSlotsText}
        </p>
      </section>

      <section
        className="sb-sc-firings"
        aria-label={`Firings for ${trigger.triggerId}`}
        data-testid={`scheduler-trigger-firings-${trigger.triggerId}`}
      >
        <h5>Firings ({trigger.firings.length})</h5>
        {trigger.firings.length === 0 ? (
          <p className="sb-empty" data-testid={`scheduler-firings-empty-${trigger.triggerId}`}>
            No recorded firings for this trigger.
          </p>
        ) : (
          <ul
            className="sb-sc-firing-list"
            data-testid={`scheduler-firing-list-${trigger.triggerId}`}
          >
            {trigger.firings.map((firing) => (
              <li
                key={firing.scheduledSlot}
                className="sb-sc-firing"
                data-testid={`scheduler-firing-${trigger.triggerId}-${firing.scheduledSlot}`}
                data-outcome={firing.outcome}
              >
                <span
                  className="sb-muted-note sb-sc-firing-time"
                  data-testid={`scheduler-firing-slot-${trigger.triggerId}-${firing.scheduledSlot}`}
                >
                  {firing.scheduledSlotText}
                </span>
                <span
                  className="sb-sc-pill"
                  data-testid={`scheduler-firing-outcome-${trigger.triggerId}-${firing.scheduledSlot}`}
                  data-outcome={firing.outcome}
                >
                  <span className={`ph ${firing.outcomeIcon}`} aria-hidden="true" />
                  {firing.outcomeLabel}
                </span>
                <span
                  className="sb-muted-note"
                  data-testid={`scheduler-firing-task-${trigger.triggerId}-${firing.scheduledSlot}`}
                >
                  Task: {firing.taskIdText}
                </span>
                <span
                  className="sb-muted-note"
                  data-testid={`scheduler-firing-debit-${trigger.triggerId}-${firing.scheduledSlot}`}
                >
                  Debit: {firing.debitText}
                </span>
                <span
                  className="sb-muted-note"
                  data-testid={`scheduler-firing-recorded-${trigger.triggerId}-${firing.scheduledSlot}`}
                >
                  Recorded at {firing.recordedAtText}
                </span>
              </li>
            ))}
          </ul>
        )}
        <p
          className="sb-sc-status"
          data-testid={`scheduler-firings-truncated-${trigger.triggerId}`}
          data-truncated={trigger.firingsTruncated ? 'true' : 'false'}
        >
          <span
            className={`ph ${trigger.firingsTruncated ? 'ph-warning-circle' : 'ph-check-circle'}`}
            aria-hidden="true"
          />
          <span>
            {trigger.firingsTruncated
              ? `Showing the most recent ${SCHEDULER_MAX_FIRINGS} firings; older firings are not included.`
              : 'Not truncated: all recorded firings are included.'}
          </span>
        </p>
      </section>
    </li>
  );
}

function SchedulerModel({ view }: { view: SchedulerViewModel }) {
  return (
    <>
      <section
        className="sb-sc-section"
        aria-label="Scheduler summary"
        data-testid="scheduler-summary"
      >
        <h4>Scheduler summary</h4>
        <p className="sb-muted-note" data-testid="scheduler-captured">
          Captured at {formatRecordedUtc(view.capturedAt)} UTC
        </p>
        <p className="sb-sc-count" data-testid="scheduler-trigger-count">
          {view.triggerCountText}
        </p>
        <p
          className="sb-sc-status"
          data-testid="scheduler-triggers-truncated"
          data-truncated={view.triggersTruncated ? 'true' : 'false'}
        >
          <span
            className={`ph ${view.triggersTruncated ? 'ph-warning-circle' : 'ph-check-circle'}`}
            aria-hidden="true"
          />
          <span>
            {view.triggersTruncated
              ? `Showing the first ${SCHEDULER_MAX_TRIGGERS} triggers; further triggers are not included.`
              : 'Not truncated: all recorded triggers are included.'}
          </span>
        </p>
      </section>

      <section
        className="sb-sc-section"
        aria-label="Recorded triggers"
        data-testid="scheduler-triggers"
      >
        <h4>Triggers ({view.triggerCount})</h4>
        {view.triggers.length === 0 ? (
          <p className="sb-empty" data-testid="scheduler-triggers-empty">
            No recorded triggers in this project.
          </p>
        ) : (
          <ul className="sb-sc-trigger-list" data-testid="scheduler-trigger-list">
            {view.triggers.map((trigger) => (
              <SchedulerTriggerCard key={trigger.triggerId} trigger={trigger} />
            ))}
          </ul>
        )}
      </section>

      <p className="sb-readonly-note" data-testid="scheduler-readonly-note">
        Read-only scheduler view · opening this view makes no model or network request · trigger
        controls, the explicit host tick and dry run and live product API routes are carried forward
        · no create, update, activate, pause, cancel, tick, dry-run, delete or edit control exists ·
        Local simulation
      </p>
    </>
  );
}

/**
 * Project-scoped read-only scheduler/trigger management view. A malformed read
 * model fails closed with the fixed reason label and renders no summary,
 * trigger, plan or firing partial data.
 */
export function SchedulerView({ model }: { model: unknown }) {
  if (model === null || model === undefined) {
    return (
      <section
        className="sb-view-panel sb-sc"
        aria-label="Scheduler management view"
        data-testid="scheduler-view"
      >
        <p className="sb-empty" data-testid="scheduler-absent">
          No scheduler read model in this fixture.
        </p>
      </section>
    );
  }
  const parsed = parseSchedulerReadModel(model);
  if (!parsed.ok) {
    return (
      <section
        className="sb-view-panel sb-sc"
        aria-label="Scheduler management view"
        data-testid="scheduler-view"
      >
        <div
          className="sb-card sb-card--resync"
          role="alert"
          data-testid="scheduler-unavailable"
          data-scheduler-reason={parsed.label}
        >
          <strong>Scheduler view unavailable · {parsed.label}</strong>
          <p>
            The recorded scheduler read model failed closed. No partial scheduler data is rendered.
          </p>
        </div>
      </section>
    );
  }
  const view = buildSchedulerView(parsed.value);
  return (
    <section
      className="sb-view-panel sb-sc"
      aria-label="Scheduler management view"
      data-testid="scheduler-view"
    >
      <div className="sb-section-head">
        <h3>Scheduler ({view.triggerCount})</h3>
        <span className="sb-muted-note">Local simulation · Read-only fixture</span>
      </div>
      <SchedulerModel view={view} />
    </section>
  );
}
