import { taskStatusPresentation, waitReasonLabel } from '../events';

export interface StatusPillProps {
  status: string;
  waitReason?: string | null;
}

/**
 * Status is never conveyed by colour alone: every pill always renders an
 * icon and a text label. Unknown statuses render an explicit unknown state.
 */
export function StatusPill({ status, waitReason = null }: StatusPillProps) {
  const presentation = taskStatusPresentation(status);
  let label = presentation.label;
  let unknownReason = false;
  if (presentation.status === 'waiting') {
    if (waitReason) {
      const reason = waitReasonLabel(waitReason);
      if (reason) {
        label = `Waiting for ${reason.toLowerCase()}`;
      } else {
        label = 'Waiting for unknown reason';
        unknownReason = true;
      }
    } else {
      label = 'Waiting for unknown reason';
      unknownReason = true;
    }
  }
  return (
    <span
      className={`sb-pill sb-pill--${presentation.tone}`}
      data-status={presentation.status ?? 'unknown'}
      data-unknown={presentation.unknown || unknownReason ? 'true' : undefined}
    >
      <span className={`ph ${presentation.icon} sb-pill-icon`} aria-hidden="true" />
      <span className="sb-pill-label">{label}</span>
    </span>
  );
}
