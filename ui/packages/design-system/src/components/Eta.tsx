import { useEffect, useState } from 'react';
import {
  ETA_COARSE_STAGE_LABELS,
  ETA_SOURCE_LABELS,
  etaLocalTimeZone,
  etaNowSeconds,
  etaPrimaryText,
  formatApproxDuration,
  formatEtaClock,
  formatKnownReset,
  formatRemaining,
  type EtaRenderContext,
  type EtaValue,
} from '../eta';
import type { TaskRow } from '../views';

/** Compact ETA text shared by list, board and timeline rows. */
function etaLineText(row: TaskRow, context: EtaRenderContext): string {
  const eta = row.eta;
  if (eta.kind === 'suppressed') {
    return eta.suppressedText ?? 'No ETA';
  }
  if (eta.kind === 'unknown' || eta.value === null) {
    return 'ETA unknown';
  }
  const primary = etaPrimaryText(eta.value, context.referenceUnixSeconds, context.timeZone);
  if (primary === null) {
    return 'ETA unknown';
  }
  return `ETA ${primary} · ${ETA_COARSE_STAGE_LABELS[eta.value.coarseStage]}`;
}

/**
 * Shared compact ETA line. It never renders a percent bar, a progress
 * element or an approximation symbol, and a known quota reset stays a
 * separate line next to the suppressed-ETA reason.
 */
export function EtaLine({ row, context }: { row: TaskRow; context: EtaRenderContext }) {
  const eta = row.eta;
  const resetText =
    eta.kind === 'suppressed' && eta.quotaResetAt !== null
      ? formatKnownReset(eta.quotaResetAt, context.referenceUnixSeconds, context.timeZone)
      : null;
  return (
    <span className="sb-eta-line" data-testid={`eta-${row.id}`} data-eta={eta.kind}>
      <span className="sb-eta-text">
        <span className="ph ph-clock" aria-hidden="true" /> {etaLineText(row, context)}
      </span>
      {resetText !== null ? (
        <span className="sb-eta-reset" data-testid={`eta-reset-${row.id}`}>
          {resetText}
        </span>
      ) : null}
    </span>
  );
}

/**
 * Client-side countdown. The server emits no per-second events (Q254): the
 * text derives from the recorded estimate and the elapsed client time, and
 * it is not a live region, so assistive technology is not interrupted.
 */
export function EtaCountdown({
  estimatedAt,
  context,
}: {
  estimatedAt: number;
  context: EtaRenderContext;
}) {
  const compute = () => formatRemaining(estimatedAt - etaNowSeconds(context));
  const [text, setText] = useState(compute);
  useEffect(() => {
    const tick = () =>
      setText((previous) => {
        const next = formatRemaining(estimatedAt - etaNowSeconds(context));
        // The text changes at minute granularity; skip identical state so the
        // one-second tick never re-renders the shell.
        return previous === next ? previous : next;
      });
    tick();
    const timer = setInterval(tick, 1000);
    return () => clearInterval(timer);
  }, [estimatedAt, context]);
  return (
    <p className="sb-eta-relative" data-testid="eta-relative">
      {text}
    </p>
  );
}

/** Uncertainty window text; exact recorded bounds, never a second estimate. */
function etaWindowText(value: EtaValue, reference: number, timeZone?: string): string {
  const earliest =
    value.earliestAt === null ? null : formatEtaClock(value.earliestAt, reference, timeZone);
  const latest =
    value.latestAt === null ? null : formatEtaClock(value.latestAt, reference, timeZone);
  if (earliest === null && latest === null) {
    return 'No window recorded';
  }
  if (earliest === null) {
    return `Latest bound ${latest} · no lower bound recorded`;
  }
  if (latest === null) {
    return `Earliest bound ${earliest} · no upper bound recorded`;
  }
  return `${earliest} to ${latest}`;
}

/**
 * Inspector ETA detail for the selected task: primary value, countdown,
 * uncertainty window, source label, coarse stage, sample size and the
 * advisory agent hint. Read-only; nothing here cancels, retries, reorders or
 * steers work.
 */
export function EtaDetailSection({
  row,
  context,
  resync = false,
}: {
  row: TaskRow | null;
  context: EtaRenderContext;
  resync?: boolean;
}) {
  const eta = row?.eta ?? null;
  const value = eta?.value ?? null;
  const reference = context.referenceUnixSeconds;
  const resetText =
    eta !== null && eta.kind === 'suppressed' && eta.quotaResetAt !== null
      ? formatKnownReset(eta.quotaResetAt, reference, context.timeZone)
      : null;
  return (
    <section
      className="sb-inspector-section"
      aria-label="Estimated completion"
      data-testid="eta-detail"
      data-eta={resync ? 'resync' : (eta?.kind ?? 'none')}
    >
      <h3>Estimated completion</h3>
      {row === null || eta === null ? (
        <p className="sb-empty">No task selected.</p>
      ) : resync ? (
        <p className="sb-muted-note" data-testid="eta-detail-resync">
          Recorded ETA values are not rendered while resync is required.
        </p>
      ) : eta.kind === 'suppressed' ? (
        <>
          <p className="sb-eta-primary" data-testid="eta-primary">
            {eta.suppressedText}
          </p>
          {row.waitReason !== null ? (
            <p className="sb-muted-note">Wait reason: {row.waitReasonText}.</p>
          ) : null}
          {eta.resumes ? (
            <p className="sb-muted-note" data-testid="eta-resume-note">
              The estimate is computed anew after resume.
            </p>
          ) : null}
          {resetText !== null ? (
            <p className="sb-eta-reset" data-testid="eta-quota-reset">
              {resetText} (recorded reset, separate from the estimate)
            </p>
          ) : null}
        </>
      ) : eta.kind === 'unknown' || value === null || value.roundedEstimatedAt === null ? (
        <>
          <p className="sb-eta-primary" data-testid="eta-primary">
            ETA unknown
          </p>
          <p className="sb-muted-note">Source: {ETA_SOURCE_LABELS.unknown}. No recorded basis.</p>
        </>
      ) : (
        <>
          <p className="sb-eta-primary" data-testid="eta-primary">
            {etaPrimaryText(value, reference, context.timeZone)}
          </p>
          {value.estimatedAt !== null ? (
            <EtaCountdown estimatedAt={value.estimatedAt} context={context} />
          ) : null}
          <dl className="sb-eta-facts">
            <div>
              <dt>Source</dt>
              <dd data-testid="eta-source">{ETA_SOURCE_LABELS[value.source]}</dd>
            </div>
            <div>
              <dt>Window</dt>
              <dd data-testid="eta-window">{etaWindowText(value, reference, context.timeZone)}</dd>
            </div>
            <div>
              <dt>Stage</dt>
              <dd data-testid="eta-stage">{ETA_COARSE_STAGE_LABELS[value.coarseStage]}</dd>
            </div>
            {value.sampleSize !== null ? (
              <div>
                <dt>Sample size</dt>
                <dd data-testid="eta-sample">{value.sampleSize}</dd>
              </div>
            ) : null}
            <div>
              <dt>Time zone</dt>
              <dd data-testid="eta-zone">{etaLocalTimeZone(context.timeZone)}</dd>
            </div>
          </dl>
        </>
      )}
      {!resync && eta !== null && eta.agentHint !== null ? (
        <p className="sb-eta-hint" data-testid="eta-agent-hint">
          Agent estimate (advisory): {formatApproxDuration(eta.agentHint.remainingSeconds)} when
          recorded · model <code>{eta.agentHint.model}</code> · attempt {eta.agentHint.attempt}. It
          does not replace the value above.
        </p>
      ) : null}
    </section>
  );
}
