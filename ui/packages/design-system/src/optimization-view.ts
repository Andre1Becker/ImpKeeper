/**
 * WP12 optimization management read-only view model.
 *
 * The model reads only the strict, fail-closed read-model payload defined by
 * `docs/contracts/optimization-view-contracts.md` (contract 1, ADR 0150). The
 * five-label evidence order binds to the WP10 `TelemetryLabel` enum in
 * `crates/synapbench-core/src/quota.rs`; the optimizer mode, target, status,
 * risk, regression-check outcome, approval-state and unit vocabularies are
 * UI-defined fixture vocabulary derived from Round 7 Q104/Q105/Q114 and the
 * WP14 brief. The model never approves, rejects, defers, tests, applies,
 * disables, rolls back, edits, creates or deletes anything and never calls an
 * optimizer, WP10, WP14, model or network API, never carries an instruction,
 * skill body, prompt, goal, diff, output, reasoning, message or secret and
 * never reads hidden reasoning. A malformed read model fails closed with a
 * fixed reason label before anything renders.
 */

import type { ParseResult } from './events';
import { formatRecordedUtcDateTime } from './views';

export const OPTIMIZATION_VIEW_CONTRACT_VERSION = 1;
export const OPTIMIZATION_PAYLOAD_INVALID = 'interface_optimization_payload';

/** Fixed WP10 `TelemetryLabel` order (`crates/synapbench-core/src/quota.rs`, 5 labels). */
export const OPTIMIZATION_EVIDENCE_LABEL_ORDER = [
  'measured',
  'provider_reported',
  'calculated',
  'estimated',
  'unknown',
] as const;
export type OptimizationEvidenceLabel = (typeof OPTIMIZATION_EVIDENCE_LABEL_ORDER)[number];
export const OPTIMIZATION_EVIDENCE_LABELS: Record<OptimizationEvidenceLabel, string> = {
  measured: 'Measured',
  provider_reported: 'Provider reported',
  calculated: 'Calculated',
  estimated: 'Estimated',
  unknown: 'Unknown',
};
export const OPTIMIZATION_EVIDENCE_ICONS: Record<OptimizationEvidenceLabel, string> = {
  measured: 'ph-gauge',
  provider_reported: 'ph-broadcast',
  calculated: 'ph-arrows-clockwise',
  estimated: 'ph-hourglass',
  unknown: 'ph-question',
};

/**
 * UI-defined optimizer mode order (Round 7 Q105: Disabled, Observe, Suggest
 * (default), Test, Apply low-risk and Custom). The WP14 brief defines no mode
 * enum yet, so the fixed order and labels are fixture vocabulary recorded in
 * the contract test; `suggest` is the default.
 */
export const OPTIMIZATION_MODE_ORDER = [
  'disabled',
  'observe',
  'suggest',
  'test',
  'apply_low_risk',
  'custom',
] as const;
export type OptimizationMode = (typeof OPTIMIZATION_MODE_ORDER)[number];
export const OPTIMIZATION_DEFAULT_MODE: OptimizationMode = 'suggest';
export const OPTIMIZATION_MODE_LABELS: Record<OptimizationMode, string> = {
  disabled: 'Disabled',
  observe: 'Observe',
  suggest: 'Suggest',
  test: 'Test',
  apply_low_risk: 'Apply low risk',
  custom: 'Custom',
};
export const OPTIMIZATION_MODE_ICONS: Record<OptimizationMode, string> = {
  disabled: 'ph-pause',
  observe: 'ph-eye',
  suggest: 'ph-lightbulb',
  test: 'ph-flask',
  apply_low_risk: 'ph-shield-check',
  custom: 'ph-sliders-horizontal',
};

/**
 * UI-defined optimization target order (WP14 scope targets: project
 * instructions, skills, memory/knowledge, routing settings, context strategy,
 * tool selection and subagent workflows).
 */
export const OPTIMIZATION_TARGET_ORDER = [
  'instructions',
  'skills',
  'knowledge',
  'routing',
  'context_strategy',
  'tool_selection',
  'subagent_workflows',
] as const;
export type OptimizationTarget = (typeof OPTIMIZATION_TARGET_ORDER)[number];
export const OPTIMIZATION_TARGET_LABELS: Record<OptimizationTarget, string> = {
  instructions: 'Instructions',
  skills: 'Skills',
  knowledge: 'Knowledge',
  routing: 'Routing',
  context_strategy: 'Context strategy',
  tool_selection: 'Tool selection',
  subagent_workflows: 'Subagent workflows',
};
export const OPTIMIZATION_TARGET_ICONS: Record<OptimizationTarget, string> = {
  instructions: 'ph-file-text',
  skills: 'ph-puzzle-piece',
  knowledge: 'ph-book-open',
  routing: 'ph-signpost',
  context_strategy: 'ph-stack',
  tool_selection: 'ph-wrench',
  subagent_workflows: 'ph-tree-structure',
};

/** UI-defined proposal status order (Round 7 Q104/Q114). */
export const OPTIMIZATION_STATUS_ORDER = [
  'proposed',
  'deferred',
  'rejected',
  'testing',
  'adopted',
  'rolled_back',
  'disabled',
] as const;
export type OptimizationStatus = (typeof OPTIMIZATION_STATUS_ORDER)[number];
export const OPTIMIZATION_STATUS_LABELS: Record<OptimizationStatus, string> = {
  proposed: 'Proposed',
  deferred: 'Deferred',
  rejected: 'Rejected',
  testing: 'Testing',
  adopted: 'Adopted',
  rolled_back: 'Rolled back',
  disabled: 'Disabled',
};
export const OPTIMIZATION_STATUS_ICONS: Record<OptimizationStatus, string> = {
  proposed: 'ph-lightbulb',
  deferred: 'ph-hourglass',
  rejected: 'ph-x-circle',
  testing: 'ph-flask',
  adopted: 'ph-check-circle',
  rolled_back: 'ph-arrow-u-up-left',
  disabled: 'ph-pause',
};

/** UI-defined proposal risk order (Round 7 Q104/Q114). */
export const OPTIMIZATION_RISK_ORDER = ['low', 'medium', 'high'] as const;
export type OptimizationRisk = (typeof OPTIMIZATION_RISK_ORDER)[number];
export const OPTIMIZATION_RISK_LABELS: Record<OptimizationRisk, string> = {
  low: 'Low',
  medium: 'Medium',
  high: 'High',
};
export const OPTIMIZATION_RISK_ICONS: Record<OptimizationRisk, string> = {
  low: 'ph-shield-check',
  medium: 'ph-warning',
  high: 'ph-warning-octagon',
};

/** UI-defined regression-check outcome order (Round 7 Q104/Q112). */
export const OPTIMIZATION_CHECK_OUTCOME_ORDER = ['not_run', 'passed', 'failed', 'blocked'] as const;
export type OptimizationCheckOutcome = (typeof OPTIMIZATION_CHECK_OUTCOME_ORDER)[number];
export const OPTIMIZATION_CHECK_OUTCOME_LABELS: Record<OptimizationCheckOutcome, string> = {
  not_run: 'Not run',
  passed: 'Passed',
  failed: 'Failed',
  blocked: 'Blocked',
};
export const OPTIMIZATION_CHECK_OUTCOME_ICONS: Record<OptimizationCheckOutcome, string> = {
  not_run: 'ph-minus-circle',
  passed: 'ph-check-circle',
  failed: 'ph-x-circle',
  blocked: 'ph-prohibit',
};

/** UI-defined approval state order (Round 7 Q104/Q105). */
export const OPTIMIZATION_APPROVAL_STATE_ORDER = [
  'not_required',
  'pending',
  'approved',
  'denied',
] as const;
export type OptimizationApprovalState = (typeof OPTIMIZATION_APPROVAL_STATE_ORDER)[number];
export const OPTIMIZATION_APPROVAL_STATE_LABELS: Record<OptimizationApprovalState, string> = {
  not_required: 'Not required',
  pending: 'Pending',
  approved: 'Approved',
  denied: 'Denied',
};
export const OPTIMIZATION_APPROVAL_STATE_ICONS: Record<OptimizationApprovalState, string> = {
  not_required: 'ph-minus',
  pending: 'ph-hourglass',
  approved: 'ph-check-circle',
  denied: 'ph-x-circle',
};

/** UI-defined unit order mirroring the analytics unit vocabulary. */
export const OPTIMIZATION_UNIT_ORDER = ['count', 'tokens', 'micros', 'seconds', 'percent'] as const;
export type OptimizationUnit = (typeof OPTIMIZATION_UNIT_ORDER)[number];
export const OPTIMIZATION_UNIT_LABELS: Record<OptimizationUnit, string> = {
  count: 'count',
  tokens: 'tokens',
  micros: 'micros',
  seconds: 'seconds',
  percent: 'percent',
};

export const OPTIMIZATION_MAX_PROPOSALS = 16;
export const OPTIMIZATION_MAX_REGRESSION_CHECKS = 8;
export const OPTIMIZATION_MAX_HISTORY = 16;
export const OPTIMIZATION_PROPOSAL_ID_MAX_CHARS = 64;
export const OPTIMIZATION_ACTOR_MAX_CHARS = 128;
export const OPTIMIZATION_TEXT_MAX_CHARS = 160;
export const OPTIMIZATION_PROJECT_TOKEN_MAX_CHARS = 128;
export const OPTIMIZATION_REVISION_MAX = 1_000_000;
export const OPTIMIZATION_VALUE_MAX = 1_000_000_000_000_000;
/** JavaScript Date displayable range in unix seconds (captured_at, updated_at, history). */
export const OPTIMIZATION_UNIX_SECONDS_MAX = 8_640_000_000_000;

export interface OptimizationMetric {
  label: OptimizationEvidenceLabel;
  value: number | null;
  unit: OptimizationUnit;
}

export interface OptimizationRegressionCheck {
  id: string;
  outcome: OptimizationCheckOutcome;
}

export interface OptimizationApproval {
  state: OptimizationApprovalState;
  actor: string | null;
}

export interface OptimizationHistoryRow {
  revision: number;
  status: OptimizationStatus;
  recorded_at: number;
}

export interface OptimizationProposal {
  proposal_id: string;
  objective: string;
  scope: string;
  target: OptimizationTarget;
  status: OptimizationStatus;
  revision: number;
  risk: OptimizationRisk;
  reversible: boolean;
  evidence_label: OptimizationEvidenceLabel;
  baseline: OptimizationMetric;
  expected_benefit: OptimizationMetric;
  measured_benefit: OptimizationMetric;
  overhead: OptimizationMetric;
  regression_checks: OptimizationRegressionCheck[];
  approval: OptimizationApproval;
  rollback_plan: string;
  rollback_available: boolean;
  updated_at: number;
  history: OptimizationHistoryRow[];
}

export interface OptimizationReadModel {
  schema_version: 1;
  project_id: string;
  captured_at: number;
  mode: OptimizationMode;
  proposals: OptimizationProposal[];
  proposals_truncated: boolean;
}

const HOST_TOKEN_PATTERN = /^[A-Za-z0-9_.:-]+$/;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function exactKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  const actual = Object.keys(value);
  return actual.length === keys.length && keys.every((key) => Object.hasOwn(value, key));
}

/** Unicode code-point count, matching Rust `chars().count()`. */
function charCount(value: string): number {
  return Array.from(value).length;
}

function hasControlCharacters(value: string): boolean {
  for (const character of value) {
    const code = character.codePointAt(0) ?? 0;
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) {
      return true;
    }
  }
  return false;
}

function isNonNegativeInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function isIntegerInRange(value: unknown, min: number, max: number): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= min && value <= max;
}

function isUnixSeconds(value: unknown): value is number {
  return isNonNegativeInt(value) && value <= OPTIMIZATION_UNIX_SECONDS_MAX;
}

function isBoundedToken(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= max &&
    HOST_TOKEN_PATTERN.test(value)
  );
}

/** Bounded single-line descriptive metadata without control characters. */
function isBoundedText(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= max &&
    !hasControlCharacters(value)
  );
}

function isLabelList(value: unknown, list: readonly string[]): value is string {
  return typeof value === 'string' && list.includes(value);
}

const TOP_LEVEL_KEYS = [
  'schema_version',
  'project_id',
  'captured_at',
  'mode',
  'proposals',
  'proposals_truncated',
] as const;
const PROPOSAL_KEYS = [
  'proposal_id',
  'objective',
  'scope',
  'target',
  'status',
  'revision',
  'risk',
  'reversible',
  'evidence_label',
  'baseline',
  'expected_benefit',
  'measured_benefit',
  'overhead',
  'regression_checks',
  'approval',
  'rollback_plan',
  'rollback_available',
  'updated_at',
  'history',
] as const;
const METRIC_KEYS = ['label', 'value', 'unit'] as const;
const CHECK_KEYS = ['id', 'outcome'] as const;
const APPROVAL_KEYS = ['state', 'actor'] as const;
const HISTORY_KEYS = ['revision', 'status', 'recorded_at'] as const;

function parseMetricValue(raw: unknown): OptimizationMetric | null {
  if (!isRecord(raw) || !exactKeys(raw, METRIC_KEYS)) {
    return null;
  }
  if (!isLabelList(raw.label, OPTIMIZATION_EVIDENCE_LABEL_ORDER)) {
    return null;
  }
  const label = raw.label as OptimizationEvidenceLabel;
  if (!isLabelList(raw.unit, OPTIMIZATION_UNIT_ORDER)) {
    return null;
  }
  const unit = raw.unit as OptimizationUnit;
  if (label === 'unknown') {
    if (raw.value !== null) {
      return null;
    }
  } else if (!isNonNegativeInt(raw.value) || raw.value > OPTIMIZATION_VALUE_MAX) {
    return null;
  }
  return { label, value: raw.value as number | null, unit };
}

function parseRegressionChecks(raw: unknown): OptimizationRegressionCheck[] | null {
  if (!Array.isArray(raw) || raw.length > OPTIMIZATION_MAX_REGRESSION_CHECKS) {
    return null;
  }
  const checks: OptimizationRegressionCheck[] = [];
  let previousId: string | null = null;
  for (const row of raw) {
    if (!isRecord(row) || !exactKeys(row, CHECK_KEYS)) {
      return null;
    }
    if (!isBoundedToken(row.id, OPTIMIZATION_PROPOSAL_ID_MAX_CHARS)) {
      return null;
    }
    const id = row.id;
    if (previousId !== null && !(id > previousId)) {
      return null;
    }
    previousId = id;
    if (!isLabelList(row.outcome, OPTIMIZATION_CHECK_OUTCOME_ORDER)) {
      return null;
    }
    checks.push({ id, outcome: row.outcome as OptimizationCheckOutcome });
  }
  return checks;
}

function parseApprovalValue(raw: unknown): OptimizationApproval | null {
  if (!isRecord(raw) || !exactKeys(raw, APPROVAL_KEYS)) {
    return null;
  }
  if (!isLabelList(raw.state, OPTIMIZATION_APPROVAL_STATE_ORDER)) {
    return null;
  }
  const state = raw.state as OptimizationApprovalState;
  if (raw.actor !== null && !isBoundedToken(raw.actor, OPTIMIZATION_ACTOR_MAX_CHARS)) {
    return null;
  }
  if ((state === 'pending' || state === 'not_required') && raw.actor !== null) {
    return null;
  }
  return { state, actor: raw.actor as string | null };
}

function parseHistoryRows(
  raw: unknown,
  proposalRevision: number,
  proposalStatus: OptimizationStatus,
  capturedAt: number,
): OptimizationHistoryRow[] | null {
  if (!Array.isArray(raw) || raw.length > OPTIMIZATION_MAX_HISTORY) {
    return null;
  }
  const history: OptimizationHistoryRow[] = [];
  let previousRevision: number | null = null;
  for (const row of raw) {
    if (!isRecord(row) || !exactKeys(row, HISTORY_KEYS)) {
      return null;
    }
    if (!isIntegerInRange(row.revision, 1, OPTIMIZATION_REVISION_MAX)) {
      return null;
    }
    const revision = row.revision;
    if (previousRevision !== null && !(revision > previousRevision)) {
      return null;
    }
    previousRevision = revision;
    if (revision > proposalRevision) {
      return null;
    }
    if (!isLabelList(row.status, OPTIMIZATION_STATUS_ORDER)) {
      return null;
    }
    if (!isUnixSeconds(row.recorded_at) || row.recorded_at > capturedAt) {
      return null;
    }
    history.push({
      revision,
      status: row.status as OptimizationStatus,
      recorded_at: row.recorded_at,
    });
  }
  if (history.length > 0) {
    const last = history[history.length - 1]!;
    if (last.revision !== proposalRevision || last.status !== proposalStatus) {
      return null;
    }
  }
  return history;
}

function parseProposalValue(raw: unknown, capturedAt: number): OptimizationProposal | null {
  if (!isRecord(raw) || !exactKeys(raw, PROPOSAL_KEYS)) {
    return null;
  }
  if (!isBoundedToken(raw.proposal_id, OPTIMIZATION_PROPOSAL_ID_MAX_CHARS)) {
    return null;
  }
  if (!isBoundedText(raw.objective, OPTIMIZATION_TEXT_MAX_CHARS)) {
    return null;
  }
  if (!isBoundedText(raw.scope, OPTIMIZATION_TEXT_MAX_CHARS)) {
    return null;
  }
  if (!isBoundedText(raw.rollback_plan, OPTIMIZATION_TEXT_MAX_CHARS)) {
    return null;
  }
  if (!isLabelList(raw.target, OPTIMIZATION_TARGET_ORDER)) {
    return null;
  }
  const target = raw.target as OptimizationTarget;
  if (!isLabelList(raw.status, OPTIMIZATION_STATUS_ORDER)) {
    return null;
  }
  const status = raw.status as OptimizationStatus;
  if (!isLabelList(raw.risk, OPTIMIZATION_RISK_ORDER)) {
    return null;
  }
  const risk = raw.risk as OptimizationRisk;
  if (!isIntegerInRange(raw.revision, 1, OPTIMIZATION_REVISION_MAX)) {
    return null;
  }
  if (typeof raw.reversible !== 'boolean') {
    return null;
  }
  if (!isLabelList(raw.evidence_label, OPTIMIZATION_EVIDENCE_LABEL_ORDER)) {
    return null;
  }
  const evidenceLabel = raw.evidence_label as OptimizationEvidenceLabel;
  const baseline = parseMetricValue(raw.baseline);
  if (baseline === null) {
    return null;
  }
  const expectedBenefit = parseMetricValue(raw.expected_benefit);
  if (expectedBenefit === null) {
    return null;
  }
  const measuredBenefit = parseMetricValue(raw.measured_benefit);
  if (measuredBenefit === null) {
    return null;
  }
  const overhead = parseMetricValue(raw.overhead);
  if (overhead === null) {
    return null;
  }
  const regressionChecks = parseRegressionChecks(raw.regression_checks);
  if (regressionChecks === null) {
    return null;
  }
  const approval = parseApprovalValue(raw.approval);
  if (approval === null) {
    return null;
  }
  if (typeof raw.rollback_available !== 'boolean') {
    return null;
  }
  if (!isUnixSeconds(raw.updated_at) || raw.updated_at > capturedAt) {
    return null;
  }
  const history = parseHistoryRows(raw.history, raw.revision, status, capturedAt);
  if (history === null) {
    return null;
  }
  return {
    proposal_id: raw.proposal_id,
    objective: raw.objective,
    scope: raw.scope,
    target,
    status,
    revision: raw.revision,
    risk,
    reversible: raw.reversible,
    evidence_label: evidenceLabel,
    baseline,
    expected_benefit: expectedBenefit,
    measured_benefit: measuredBenefit,
    overhead,
    regression_checks: regressionChecks,
    approval,
    rollback_plan: raw.rollback_plan,
    rollback_available: raw.rollback_available,
    updated_at: raw.updated_at,
    history,
  };
}

/**
 * Strict fail-closed validation of the WP12 optimization read model. Any
 * missing or extra key (including content-bearing or secret-shaped fields),
 * unsupported schema version, reserved `global` project id, wrong type,
 * out-of-range or unsafe value, control character, over-long text, duplicate
 * or out-of-order proposal, regression check or history row, unknown
 * vocabulary value, unknown value/unit inconsistency, approval actor
 * invariant violation, history invariant violation, inconsistent truncation
 * rule or timestamp bound violation fails with `interface_optimization_payload`
 * before render.
 */
export function parseOptimizationReadModel(input: unknown): ParseResult<OptimizationReadModel> {
  const fail = { ok: false as const, label: OPTIMIZATION_PAYLOAD_INVALID };
  if (!isRecord(input) || !exactKeys(input, TOP_LEVEL_KEYS)) {
    return fail;
  }
  if (input.schema_version !== OPTIMIZATION_VIEW_CONTRACT_VERSION) {
    return fail;
  }
  if (
    !isBoundedToken(input.project_id, OPTIMIZATION_PROJECT_TOKEN_MAX_CHARS) ||
    input.project_id === 'global'
  ) {
    return fail;
  }
  const capturedAt = input.captured_at;
  if (!isUnixSeconds(capturedAt)) {
    return fail;
  }
  if (!isLabelList(input.mode, OPTIMIZATION_MODE_ORDER)) {
    return fail;
  }
  if (!Array.isArray(input.proposals) || input.proposals.length > OPTIMIZATION_MAX_PROPOSALS) {
    return fail;
  }
  const proposals: OptimizationProposal[] = [];
  let previousId: string | null = null;
  for (const rawProposal of input.proposals) {
    const proposal = parseProposalValue(rawProposal, capturedAt);
    if (proposal === null) {
      return fail;
    }
    if (previousId !== null && !(proposal.proposal_id > previousId)) {
      return fail;
    }
    previousId = proposal.proposal_id;
    proposals.push(proposal);
  }
  if (typeof input.proposals_truncated !== 'boolean') {
    return fail;
  }
  if (input.proposals_truncated !== (proposals.length === OPTIMIZATION_MAX_PROPOSALS)) {
    return fail;
  }
  return {
    ok: true,
    value: {
      schema_version: OPTIMIZATION_VIEW_CONTRACT_VERSION,
      project_id: input.project_id,
      captured_at: capturedAt,
      mode: input.mode as OptimizationMode,
      proposals,
      proposals_truncated: input.proposals_truncated,
    },
  };
}

export interface OptimizationMetricView {
  metricLabel: string;
  label: OptimizationEvidenceLabel;
  labelText: string;
  labelIcon: string;
  value: number | null;
  valueText: string;
  unit: OptimizationUnit;
}

export interface OptimizationCheckView {
  id: string;
  outcome: OptimizationCheckOutcome;
  outcomeLabel: string;
  outcomeIcon: string;
}

export interface OptimizationHistoryView {
  revision: number;
  status: OptimizationStatus;
  statusLabel: string;
  statusIcon: string;
  recordedAtText: string;
}

export interface OptimizationProposalView {
  proposalId: string;
  objective: string;
  scope: string;
  target: OptimizationTarget;
  targetLabel: string;
  targetIcon: string;
  status: OptimizationStatus;
  statusLabel: string;
  statusIcon: string;
  risk: OptimizationRisk;
  riskLabel: string;
  riskIcon: string;
  revision: number;
  reversibleText: string;
  evidenceLabel: OptimizationEvidenceLabel;
  evidenceLabelText: string;
  evidenceLabelIcon: string;
  baseline: OptimizationMetricView;
  expectedBenefit: OptimizationMetricView;
  measuredBenefit: OptimizationMetricView;
  overhead: OptimizationMetricView;
  regressionChecks: OptimizationCheckView[];
  approvalState: OptimizationApprovalState;
  approvalStateLabel: string;
  approvalStateIcon: string;
  approvalActorText: string;
  rollbackPlan: string;
  rollbackAvailableText: string;
  updatedAtText: string;
  history: OptimizationHistoryView[];
}

export interface OptimizationView {
  capturedAt: number;
  mode: OptimizationMode;
  modeLabel: string;
  modeIcon: string;
  proposalCount: number;
  proposalCountText: string;
  proposalsTruncated: boolean;
  proposals: OptimizationProposalView[];
}

/** `Unknown` for an absent value; a known value with its unit when one is given. */
export function optimizationValueText(value: number | null, unit?: OptimizationUnit): string {
  if (value === null) {
    return 'Unknown';
  }
  return unit === undefined ? String(value) : `${value} ${unit}`;
}

function utcDateTimeText(unixSeconds: number): string {
  return `${formatRecordedUtcDateTime(unixSeconds)} UTC`;
}

function metricViewRow(metric: OptimizationMetric, metricLabel: string): OptimizationMetricView {
  return {
    metricLabel,
    label: metric.label,
    labelText: OPTIMIZATION_EVIDENCE_LABELS[metric.label],
    labelIcon: OPTIMIZATION_EVIDENCE_ICONS[metric.label],
    value: metric.value,
    valueText: optimizationValueText(metric.value, metric.unit),
    unit: metric.unit,
  };
}

function checkViewRow(check: OptimizationRegressionCheck): OptimizationCheckView {
  return {
    id: check.id,
    outcome: check.outcome,
    outcomeLabel: OPTIMIZATION_CHECK_OUTCOME_LABELS[check.outcome],
    outcomeIcon: OPTIMIZATION_CHECK_OUTCOME_ICONS[check.outcome],
  };
}

function historyViewRow(row: OptimizationHistoryRow): OptimizationHistoryView {
  return {
    revision: row.revision,
    status: row.status,
    statusLabel: OPTIMIZATION_STATUS_LABELS[row.status],
    statusIcon: OPTIMIZATION_STATUS_ICONS[row.status],
    recordedAtText: utcDateTimeText(row.recorded_at),
  };
}

function proposalViewRow(proposal: OptimizationProposal): OptimizationProposalView {
  return {
    proposalId: proposal.proposal_id,
    objective: proposal.objective,
    scope: proposal.scope,
    target: proposal.target,
    targetLabel: OPTIMIZATION_TARGET_LABELS[proposal.target],
    targetIcon: OPTIMIZATION_TARGET_ICONS[proposal.target],
    status: proposal.status,
    statusLabel: OPTIMIZATION_STATUS_LABELS[proposal.status],
    statusIcon: OPTIMIZATION_STATUS_ICONS[proposal.status],
    risk: proposal.risk,
    riskLabel: OPTIMIZATION_RISK_LABELS[proposal.risk],
    riskIcon: OPTIMIZATION_RISK_ICONS[proposal.risk],
    revision: proposal.revision,
    reversibleText: proposal.reversible ? 'Yes' : 'No',
    evidenceLabel: proposal.evidence_label,
    evidenceLabelText: OPTIMIZATION_EVIDENCE_LABELS[proposal.evidence_label],
    evidenceLabelIcon: OPTIMIZATION_EVIDENCE_ICONS[proposal.evidence_label],
    baseline: metricViewRow(proposal.baseline, 'Baseline'),
    expectedBenefit: metricViewRow(proposal.expected_benefit, 'Expected benefit'),
    measuredBenefit: metricViewRow(proposal.measured_benefit, 'Measured benefit'),
    overhead: metricViewRow(proposal.overhead, 'Overhead'),
    regressionChecks: proposal.regression_checks.map(checkViewRow),
    approvalState: proposal.approval.state,
    approvalStateLabel: OPTIMIZATION_APPROVAL_STATE_LABELS[proposal.approval.state],
    approvalStateIcon: OPTIMIZATION_APPROVAL_STATE_ICONS[proposal.approval.state],
    approvalActorText: proposal.approval.actor ?? 'None',
    rollbackPlan: proposal.rollback_plan,
    rollbackAvailableText: proposal.rollback_available ? 'Yes' : 'No',
    updatedAtText: utcDateTimeText(proposal.updated_at),
    history: proposal.history.map(historyViewRow),
  };
}

export function buildOptimizationView(model: OptimizationReadModel): OptimizationView {
  const proposalCount = model.proposals.length;
  return {
    capturedAt: model.captured_at,
    mode: model.mode,
    modeLabel: OPTIMIZATION_MODE_LABELS[model.mode],
    modeIcon: OPTIMIZATION_MODE_ICONS[model.mode],
    proposalCount,
    proposalCountText: `${proposalCount} recorded ${proposalCount === 1 ? 'proposal' : 'proposals'}`,
    proposalsTruncated: model.proposals_truncated,
    proposals: model.proposals.map(proposalViewRow),
  };
}
