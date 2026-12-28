/**
 * The approval decision controls shared by the approval inbox and the chat
 * window: one pending approval, and the confirmation that names its scope hash.
 */
import type { Ref } from 'react';
import {
  formatLiveTimestamp,
  LIVE_API_BASE_INVALID,
  LIVE_CONTRACT_VERSION,
  LIVE_PAYLOAD_INVALID,
  liveApprovalDecisionErrorLabel,
} from '../live';
import type { LiveApprovalDecision, LiveApprovalSummary } from '../live';

const APPROVAL_PARAMETERS_RENDER_MAX_CHARS = 2000;

export function approvalErrorText(label: string): string {
  if (label === 'network_error') {
    return 'The product API is not reachable.';
  }
  if (label === LIVE_PAYLOAD_INVALID) {
    return 'Unexpected product API response.';
  }
  if (label === LIVE_CONTRACT_VERSION || label === LIVE_API_BASE_INVALID) {
    return label;
  }
  return liveApprovalDecisionErrorLabel(label);
}

/** Read-only bounded rendering of an approval's parameters object (escaped). */
function formatApprovalParameters(parameters: Record<string, unknown>): string {
  let text: string;
  try {
    text = JSON.stringify(parameters, null, 2) ?? '{}';
  } catch {
    return 'Unreadable parameters';
  }
  if (text.length > APPROVAL_PARAMETERS_RENDER_MAX_CHARS) {
    return `${text.slice(0, APPROVAL_PARAMETERS_RENDER_MAX_CHARS)}… (truncated)`;
  }
  return text;
}

export function LiveApprovalCard({
  approval,
  testIdPrefix,
  disabled,
  onReview,
}: {
  approval: LiveApprovalSummary;
  testIdPrefix: string;
  disabled: boolean;
  onReview: (trigger: HTMLButtonElement, decision: LiveApprovalDecision) => void;
}) {
  return (
    <>
      <span className="sb-live-task-head">
        <code className="sb-live-task-id">{approval.approval_id}</code>
        <span className="sb-live-conn-state">
          <span className="ph ph-shield-check" aria-hidden="true" />
          {approval.status}
        </span>
      </span>
      <span className="sb-live-task-meta">
        Project {approval.project_id} · Task{' '}
        {approval.task_id.length > 0 ? approval.task_id : 'project scope'} · Tool {approval.tool} ·
        Operation {approval.operation} · Target {approval.target} · Risk {approval.risk}
      </span>
      <span className="sb-live-task-meta">
        Credential scope:{' '}
        {approval.credential_scope.length === 0 ? 'none' : approval.credential_scope.join(', ')} ·
        One-time: {approval.one_time ? 'yes' : 'no'} · Created{' '}
        {formatLiveTimestamp(approval.created_at)} ·{' '}
        {approval.expires_at === null
          ? 'No expiry'
          : `Expires ${formatLiveTimestamp(approval.expires_at)}`}
      </span>
      <span className="sb-live-task-meta">
        Scope hash <code>{approval.scope_hash}</code> · Decided{' '}
        {approval.decided_at === null ? 'None' : formatLiveTimestamp(approval.decided_at)} · Decided
        by {approval.decided_by === null ? 'None' : approval.decided_by}
      </span>
      <pre
        className="sb-live-approval-parameters"
        data-testid={`${testIdPrefix}-parameters-${approval.approval_id}`}
      >
        {formatApprovalParameters(approval.parameters)}
      </pre>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-button"
          data-testid={`${testIdPrefix}-approve-${approval.approval_id}`}
          disabled={disabled}
          onClick={(event) => onReview(event.currentTarget, 'approve')}
        >
          Approve approval
        </button>
        <button
          type="button"
          className="sb-live-button"
          data-testid={`${testIdPrefix}-deny-${approval.approval_id}`}
          disabled={disabled}
          onClick={(event) => onReview(event.currentTarget, 'deny')}
        >
          Deny approval
        </button>
      </div>
    </>
  );
}

export function LiveApprovalConfirm({
  testIdPrefix,
  pending,
  project,
  busy,
  confirmRef,
  onConfirm,
  onClose,
}: {
  testIdPrefix: string;
  pending: { approvalId: string; decision: LiveApprovalDecision; scopeHash: string };
  project: string;
  busy: boolean;
  confirmRef: Ref<HTMLButtonElement>;
  onConfirm: () => void;
  onClose: () => void;
}) {
  return (
    <div
      className="sb-live-confirm"
      role="group"
      aria-label="Confirm approval decision"
      data-testid={`${testIdPrefix}-confirm-panel`}
    >
      <p data-testid={`${testIdPrefix}-confirm-text`}>
        {pending.decision === 'approve' ? 'Approve' : 'Deny'} approval{' '}
        <code>{pending.approvalId}</code> in project <code>{project}</code> with expected scope hash{' '}
        <code>{pending.scopeHash}</code>? This sends one decision request to the product API.
      </p>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-primary"
          data-testid={`${testIdPrefix}-confirm`}
          ref={confirmRef}
          aria-disabled={busy}
          onClick={onConfirm}
        >
          Confirm approval decision
        </button>
        <button
          type="button"
          className="sb-live-button"
          data-testid={`${testIdPrefix}-close`}
          aria-disabled={busy}
          onClick={onClose}
        >
          Close confirmation
        </button>
      </div>
    </div>
  );
}
