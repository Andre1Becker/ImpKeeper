import { formatRecordedUtc } from '../views';
import {
  OPTIMIZATION_MAX_PROPOSALS,
  buildOptimizationView,
  parseOptimizationReadModel,
  type OptimizationMetricView,
  type OptimizationProposalView,
  type OptimizationView as OptimizationViewModel,
} from '../optimization-view';

function MetricRow({
  proposal,
  keyName,
  metric,
}: {
  proposal: OptimizationProposalView;
  keyName: 'baseline' | 'expected-benefit' | 'measured-benefit' | 'overhead';
  metric: OptimizationMetricView;
}) {
  const testId = `optimization-metric-${proposal.proposalId}-${keyName}`;
  return (
    <li className="sb-opt-metric" data-testid={testId} data-label={metric.label}>
      <span className="sb-task-title">{metric.metricLabel}</span>
      <span
        className="sb-opt-pill"
        data-testid={`optimization-metric-label-${proposal.proposalId}-${keyName}`}
        data-label={metric.label}
      >
        <span className={`ph ${metric.labelIcon}`} aria-hidden="true" />
        {metric.labelText}
      </span>
      <span
        className="sb-opt-metric-value"
        data-testid={`optimization-metric-value-${proposal.proposalId}-${keyName}`}
      >
        {metric.valueText}
      </span>
    </li>
  );
}

function OptimizationProposalCard({ proposal }: { proposal: OptimizationProposalView }) {
  const id = proposal.proposalId;
  return (
    <li className="sb-opt-proposal" data-testid={`optimization-proposal-${id}`} data-proposal={id}>
      <h5 className="sb-opt-proposal-heading">
        <span className="sb-task-title">{id}</span>
      </h5>
      <div className="sb-opt-pill-row">
        <span
          className="sb-opt-pill"
          data-testid={`optimization-proposal-status-${id}`}
          data-status={proposal.status}
        >
          <span className={`ph ${proposal.statusIcon}`} aria-hidden="true" />
          {proposal.statusLabel}
        </span>
        <span
          className="sb-opt-pill"
          data-testid={`optimization-proposal-target-${id}`}
          data-target={proposal.target}
        >
          <span className={`ph ${proposal.targetIcon}`} aria-hidden="true" />
          {proposal.targetLabel}
        </span>
        <span
          className="sb-opt-pill"
          data-testid={`optimization-proposal-risk-${id}`}
          data-risk={proposal.risk}
        >
          <span className={`ph ${proposal.riskIcon}`} aria-hidden="true" />
          {proposal.riskLabel}
        </span>
        <span
          className="sb-opt-pill"
          data-testid={`optimization-proposal-evidence-${id}`}
          data-label={proposal.evidenceLabel}
        >
          <span className={`ph ${proposal.evidenceLabelIcon}`} aria-hidden="true" />
          {proposal.evidenceLabelText}
        </span>
      </div>
      <dl className="sb-opt-facts">
        <div>
          <dt>Revision</dt>
          <dd data-testid={`optimization-proposal-revision-${id}`}>{proposal.revision}</dd>
        </div>
        <div>
          <dt>Reversible</dt>
          <dd data-testid={`optimization-proposal-reversible-${id}`}>{proposal.reversibleText}</dd>
        </div>
        <div>
          <dt>Objective</dt>
          <dd data-testid={`optimization-proposal-objective-${id}`}>{proposal.objective}</dd>
        </div>
        <div>
          <dt>Scope</dt>
          <dd data-testid={`optimization-proposal-scope-${id}`}>{proposal.scope}</dd>
        </div>
      </dl>

      <section
        className="sb-opt-metrics"
        aria-label={`Metrics for ${id}`}
        data-testid={`optimization-proposal-metrics-${id}`}
      >
        <h5>Metrics</h5>
        <ul className="sb-opt-metric-list" data-testid={`optimization-metric-list-${id}`}>
          <MetricRow proposal={proposal} keyName="baseline" metric={proposal.baseline} />
          <MetricRow
            proposal={proposal}
            keyName="expected-benefit"
            metric={proposal.expectedBenefit}
          />
          <MetricRow
            proposal={proposal}
            keyName="measured-benefit"
            metric={proposal.measuredBenefit}
          />
          <MetricRow proposal={proposal} keyName="overhead" metric={proposal.overhead} />
        </ul>
      </section>

      <section
        className="sb-opt-checks"
        aria-label={`Regression checks for ${id}`}
        data-testid={`optimization-proposal-checks-${id}`}
      >
        <h5>Regression checks ({proposal.regressionChecks.length})</h5>
        {proposal.regressionChecks.length === 0 ? (
          <p className="sb-empty" data-testid={`optimization-checks-empty-${id}`}>
            No regression checks recorded.
          </p>
        ) : (
          <ul className="sb-opt-check-list" data-testid={`optimization-check-list-${id}`}>
            {proposal.regressionChecks.map((check) => (
              <li
                key={check.id}
                className="sb-opt-check"
                data-testid={`optimization-check-${id}-${check.id}`}
              >
                <span className="sb-task-title">{check.id}</span>
                <span
                  className="sb-opt-pill"
                  data-testid={`optimization-check-outcome-${id}-${check.id}`}
                  data-outcome={check.outcome}
                >
                  <span className={`ph ${check.outcomeIcon}`} aria-hidden="true" />
                  {check.outcomeLabel}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section
        className="sb-opt-approval"
        aria-label={`Approval for ${id}`}
        data-testid={`optimization-proposal-approval-${id}`}
      >
        <h5>Approval</h5>
        <p className="sb-opt-line">
          <span
            className="sb-opt-pill"
            data-testid={`optimization-approval-state-${id}`}
            data-state={proposal.approvalState}
          >
            <span className={`ph ${proposal.approvalStateIcon}`} aria-hidden="true" />
            {proposal.approvalStateLabel}
          </span>
        </p>
        <p className="sb-muted-note" data-testid={`optimization-approval-actor-${id}`}>
          Actor: {proposal.approvalActorText}
        </p>
      </section>

      <section
        className="sb-opt-rollback"
        aria-label={`Rollback for ${id}`}
        data-testid={`optimization-proposal-rollback-${id}`}
      >
        <h5>Rollback</h5>
        <p className="sb-muted-note" data-testid={`optimization-rollback-plan-${id}`}>
          Rollback plan: {proposal.rollbackPlan}
        </p>
        <p className="sb-muted-note" data-testid={`optimization-rollback-available-${id}`}>
          Rollback available: {proposal.rollbackAvailableText}
        </p>
      </section>

      <section
        className="sb-opt-history"
        aria-label={`History for ${id}`}
        data-testid={`optimization-proposal-history-${id}`}
      >
        <h5>History ({proposal.history.length})</h5>
        <p className="sb-muted-note" data-testid={`optimization-updated-${id}`}>
          Updated {proposal.updatedAtText}
        </p>
        {proposal.history.length === 0 ? (
          <p className="sb-empty" data-testid={`optimization-history-empty-${id}`}>
            No recorded history.
          </p>
        ) : (
          <ul className="sb-opt-history-list" data-testid={`optimization-history-list-${id}`}>
            {proposal.history.map((entry) => (
              <li
                key={entry.revision}
                className="sb-opt-history-row"
                data-testid={`optimization-history-row-${id}-${entry.revision}`}
                data-status={entry.status}
              >
                <span className="sb-muted-note">Revision {entry.revision}</span>
                <span
                  className="sb-opt-pill"
                  data-testid={`optimization-history-status-${id}-${entry.revision}`}
                  data-status={entry.status}
                >
                  <span className={`ph ${entry.statusIcon}`} aria-hidden="true" />
                  {entry.statusLabel}
                </span>
                <span
                  className="sb-muted-note"
                  data-testid={`optimization-history-recorded-${id}-${entry.revision}`}
                >
                  {entry.recordedAtText}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>
    </li>
  );
}

function OptimizationModel({ view }: { view: OptimizationViewModel }) {
  return (
    <>
      <section
        className="sb-opt-section"
        aria-label="Optimization summary"
        data-testid="optimization-summary"
      >
        <h4>Optimization summary</h4>
        <p className="sb-muted-note" data-testid="optimization-captured">
          Captured at {formatRecordedUtc(view.capturedAt)} UTC
        </p>
        <p className="sb-opt-mode" data-testid="optimization-mode" data-mode={view.mode}>
          <span className={`ph ${view.modeIcon}`} aria-hidden="true" />
          Optimizer mode: {view.modeLabel}
        </p>
        <p className="sb-muted-note" data-testid="optimization-mode-note">
          Suggest is the default optimizer mode; proposals never change configuration without
          explicit approval.
        </p>
        <p className="sb-muted-note" data-testid="optimization-legend">
          Values are labelled Measured / Provider reported / Calculated / Estimated / Unknown;
          Unknown is never rendered as 0.
        </p>
        <p className="sb-opt-count" data-testid="optimization-proposal-count">
          {view.proposalCountText}
        </p>
        <p
          className="sb-opt-status"
          data-testid="optimization-proposals-truncated"
          data-truncated={view.proposalsTruncated ? 'true' : 'false'}
        >
          <span
            className={`ph ${view.proposalsTruncated ? 'ph-warning-circle' : 'ph-check-circle'}`}
            aria-hidden="true"
          />
          <span>
            {view.proposalsTruncated
              ? `Showing the first ${OPTIMIZATION_MAX_PROPOSALS} proposals; further proposals are not included.`
              : 'Not truncated: all recorded proposals are included.'}
          </span>
        </p>
      </section>

      <section
        className="sb-opt-section"
        aria-label="Recorded optimization proposals"
        data-testid="optimization-proposals"
      >
        <h4>Proposals ({view.proposalCount})</h4>
        {view.proposals.length === 0 ? (
          <p className="sb-empty" data-testid="optimization-proposals-empty">
            No recorded optimization proposals in this project.
          </p>
        ) : (
          <ul className="sb-opt-proposal-list" data-testid="optimization-proposal-list">
            {view.proposals.map((proposal) => (
              <OptimizationProposalCard key={proposal.proposalId} proposal={proposal} />
            ))}
          </ul>
        )}
      </section>

      <p className="sb-readonly-note" data-testid="optimization-readonly-note">
        Read-only optimization view · opening this view makes no model or network request · proposal
        controls (approve, reject, defer, test, disable, roll back), the WP14 evaluation and
        regression backend and live product API routes are carried forward · WP14 is not implemented
        (fixture-only read model) · no approve, reject, defer, test, disable, roll back, apply,
        edit, create or delete control exists · Local simulation
      </p>
    </>
  );
}

/**
 * Project-scoped read-only optimization management view. A malformed read
 * model fails closed with the fixed reason label and renders no summary,
 * proposal, metric, check or history partial data.
 */
export function OptimizationView({ model }: { model: unknown }) {
  if (model === null || model === undefined) {
    return (
      <section
        className="sb-view-panel sb-opt"
        aria-label="Optimization management view"
        data-testid="optimization-view"
      >
        <p className="sb-empty" data-testid="optimization-absent">
          No optimization read model in this fixture.
        </p>
      </section>
    );
  }
  const parsed = parseOptimizationReadModel(model);
  if (!parsed.ok) {
    return (
      <section
        className="sb-view-panel sb-opt"
        aria-label="Optimization management view"
        data-testid="optimization-view"
      >
        <div
          className="sb-card sb-card--resync"
          role="alert"
          data-testid="optimization-unavailable"
          data-optimization-reason={parsed.label}
        >
          <strong>Optimization view unavailable · {parsed.label}</strong>
          <p>
            The recorded optimization read model failed closed. No partial optimization data is
            rendered.
          </p>
        </div>
      </section>
    );
  }
  const view = buildOptimizationView(parsed.value);
  return (
    <section
      className="sb-view-panel sb-opt"
      aria-label="Optimization management view"
      data-testid="optimization-view"
    >
      <div className="sb-section-head">
        <h3>Optimization ({view.proposalCount})</h3>
        <span className="sb-muted-note">Local simulation · Read-only fixture</span>
      </div>
      <OptimizationModel view={view} />
    </section>
  );
}
