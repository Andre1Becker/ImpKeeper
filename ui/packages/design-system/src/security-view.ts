/**
 * WP02/WP12 security dashboard management read-only view model.
 *
 * The model reads only the strict, fail-closed read-model payload defined by
 * `docs/contracts/security-view-contracts.md` (contract 1, ADR 0145) and the
 * WP02 audit vocabulary. It never calls an audit or vault API, never revokes,
 * unlocks, locks, exports, edits or deletes anything, never carries a secret,
 * credential value, audit detail payload or raw free text and never reads
 * hidden reasoning. A malformed read model fails closed with a fixed reason
 * label before any summary or entry renders.
 */

import type { ParseResult } from './events';

export const SECURITY_VIEW_CONTRACT_VERSION = 1;
export const SECURITY_PAYLOAD_INVALID = 'interface_security_payload';

/** Fixed WP02 `AuditAction` order (`crates/synapbench-security/src/audit.rs`, 20 tokens). */
export const SECURITY_ACTION_ORDER = [
  'auth_success',
  'auth_failure',
  'session_revoked',
  'enrollment',
  'grant_created',
  'grant_revoked',
  'approval_requested',
  'approval_decided',
  'credential_use',
  'credential_denied',
  'target_checked',
  'blocked_action',
  'sandbox_violation',
  'browser_session',
  'remote_session',
  'policy_change',
  'telemetry_prune',
  'vault_unlocked',
  'vault_locked',
  'vault_rotated',
] as const;
export type SecurityActionId = (typeof SECURITY_ACTION_ORDER)[number];
export const SECURITY_ACTION_LABELS: Record<SecurityActionId, string> = {
  auth_success: 'Auth success',
  auth_failure: 'Auth failure',
  session_revoked: 'Session revoked',
  enrollment: 'Enrollment',
  grant_created: 'Grant created',
  grant_revoked: 'Grant revoked',
  approval_requested: 'Approval requested',
  approval_decided: 'Approval decided',
  credential_use: 'Credential use',
  credential_denied: 'Credential denied',
  target_checked: 'Target checked',
  blocked_action: 'Blocked action',
  sandbox_violation: 'Sandbox violation',
  browser_session: 'Browser session',
  remote_session: 'Remote session',
  policy_change: 'Policy change',
  telemetry_prune: 'Telemetry prune',
  vault_unlocked: 'Vault unlocked',
  vault_locked: 'Vault locked',
  vault_rotated: 'Vault rotated',
};

/**
 * UI-defined audit outcome fixture vocabulary. Rust stores the audit outcome as
 * a free-form `outcome: String` with no enum; every label below is a literal
 * used in `crates/synapbench-security/src` and is bound in the contract test.
 */
export const SECURITY_OUTCOME_ORDER = [
  'allowed',
  'denied',
  'created',
  'revoked',
  'locked',
  'unlocked',
  'rotated',
  'confirmed',
  'intent',
  'worker_failed',
  'redaction_failed',
] as const;
export type SecurityOutcomeId = (typeof SECURITY_OUTCOME_ORDER)[number];
export const SECURITY_OUTCOME_LABELS: Record<SecurityOutcomeId, string> = {
  allowed: 'Allowed',
  denied: 'Denied',
  created: 'Created',
  revoked: 'Revoked',
  locked: 'Locked',
  unlocked: 'Unlocked',
  rotated: 'Rotated',
  confirmed: 'Confirmed',
  intent: 'Intent',
  worker_failed: 'Worker failed',
  redaction_failed: 'Redaction failed',
};
export const SECURITY_OUTCOME_ICONS: Record<SecurityOutcomeId, string> = {
  allowed: 'ph-check-circle',
  denied: 'ph-prohibit',
  created: 'ph-plus-circle',
  revoked: 'ph-prohibit',
  locked: 'ph-lock',
  unlocked: 'ph-lock-open',
  rotated: 'ph-arrows-clockwise',
  confirmed: 'ph-seal-check',
  intent: 'ph-note',
  worker_failed: 'ph-warning-circle',
  redaction_failed: 'ph-warning-octagon',
};

/**
 * UI-defined Q53 category order. The Rust audit vocabulary has no category
 * enum, so the fixed order and action mapping are fixture vocabulary; every
 * Rust `AuditAction` token belongs to exactly one category and the
 * `plugins_extensions` and `transfers` categories own the empty action set in
 * version 1 because no Rust audit action token exists for them.
 */
export const SECURITY_CATEGORY_ORDER = [
  'grants',
  'approvals',
  'credential_use',
  'targets',
  'authentication',
  'blocked_actions',
  'sandbox_violations',
  'browser_remote_sessions',
  'plugins_extensions',
  'transfers',
  'policy_changes',
] as const;
export type SecurityCategoryId = (typeof SECURITY_CATEGORY_ORDER)[number];
export const SECURITY_CATEGORY_LABELS: Record<SecurityCategoryId, string> = {
  grants: 'Grants',
  approvals: 'Approvals',
  credential_use: 'Credential use',
  targets: 'Targets',
  authentication: 'Authentication',
  blocked_actions: 'Blocked actions',
  sandbox_violations: 'Sandbox violations',
  browser_remote_sessions: 'Browser and remote sessions',
  plugins_extensions: 'Plugins and extensions',
  transfers: 'Transfers',
  policy_changes: 'Policy changes',
};
export const SECURITY_CATEGORY_ACTIONS: Record<SecurityCategoryId, readonly SecurityActionId[]> = {
  grants: ['grant_created', 'grant_revoked'],
  approvals: ['approval_requested', 'approval_decided'],
  credential_use: ['credential_use', 'credential_denied'],
  targets: ['target_checked'],
  authentication: [
    'auth_success',
    'auth_failure',
    'session_revoked',
    'enrollment',
    'vault_unlocked',
    'vault_locked',
    'vault_rotated',
  ],
  blocked_actions: ['blocked_action'],
  sandbox_violations: ['sandbox_violation'],
  browser_remote_sessions: ['browser_session', 'remote_session'],
  plugins_extensions: [],
  transfers: [],
  policy_changes: ['policy_change', 'telemetry_prune'],
};

export const SECURITY_TOKEN_MAX_CHARS = 128;
export const SECURITY_MAX_ENTRIES = 128;
export const SECURITY_MAX_CATEGORY_ENTRIES = 8;
/** JavaScript Date displayable range in unix seconds (captured_at, created_at). */
export const SECURITY_UNIX_SECONDS_MAX = 8_640_000_000_000;

export interface SecurityEntry {
  seq: number;
  action: SecurityActionId;
  outcome: SecurityOutcomeId;
  actor: string;
  target: string;
  created_at: number;
}

export interface SecurityReadModel {
  schema_version: 1;
  project_id: string;
  captured_at: number;
  truncated: boolean;
  entries: SecurityEntry[];
}

const HOST_TOKEN_PATTERN = /^[A-Za-z0-9_.:-]+$/;
const REFERENCE_PATTERN = /^[A-Za-z0-9_.:/@-]+$/;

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

function isNonNegativeInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function isPositiveInt(value: unknown): value is number {
  return isNonNegativeInt(value) && value >= 1;
}

function isUnixSeconds(value: unknown): value is number {
  return isNonNegativeInt(value) && value <= SECURITY_UNIX_SECONDS_MAX;
}

function isBoundedHostToken(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= max &&
    HOST_TOKEN_PATTERN.test(value)
  );
}

function isBoundedReference(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= max &&
    REFERENCE_PATTERN.test(value)
  );
}

function isLabelList(value: unknown, list: readonly string[]): boolean {
  return typeof value === 'string' && list.includes(value);
}

const TOP_LEVEL_KEYS = [
  'schema_version',
  'project_id',
  'captured_at',
  'truncated',
  'entries',
] as const;
const ENTRY_KEYS = ['seq', 'action', 'outcome', 'actor', 'target', 'created_at'] as const;

/**
 * Strict fail-closed validation of the WP02/WP12 security read model. Any
 * missing or extra key (including detail-bearing or secret-shaped fields),
 * out-of-range value, duplicate or out-of-order entry, unknown action or
 * outcome label, future timestamp or inconsistent truncation flag fails with
 * `interface_security_payload` before render.
 */
export function parseSecurityReadModel(input: unknown): ParseResult<SecurityReadModel> {
  const fail = { ok: false as const, label: SECURITY_PAYLOAD_INVALID };
  if (!isRecord(input) || !exactKeys(input, TOP_LEVEL_KEYS)) {
    return fail;
  }
  if (input.schema_version !== SECURITY_VIEW_CONTRACT_VERSION) {
    return fail;
  }
  if (
    !isBoundedHostToken(input.project_id, SECURITY_TOKEN_MAX_CHARS) ||
    input.project_id === 'global'
  ) {
    return fail;
  }
  const capturedAt = input.captured_at;
  if (!isUnixSeconds(capturedAt)) {
    return fail;
  }
  if (!Array.isArray(input.entries) || input.entries.length > SECURITY_MAX_ENTRIES) {
    return fail;
  }
  const entries: SecurityEntry[] = [];
  let previousSeq = 0;
  for (const raw of input.entries) {
    if (!isRecord(raw) || !exactKeys(raw, ENTRY_KEYS)) {
      return fail;
    }
    if (
      !isPositiveInt(raw.seq) ||
      !isLabelList(raw.action, SECURITY_ACTION_ORDER) ||
      !isLabelList(raw.outcome, SECURITY_OUTCOME_ORDER) ||
      !isBoundedReference(raw.actor, SECURITY_TOKEN_MAX_CHARS) ||
      !isBoundedReference(raw.target, SECURITY_TOKEN_MAX_CHARS) ||
      !isUnixSeconds(raw.created_at) ||
      raw.created_at > capturedAt ||
      raw.seq <= previousSeq
    ) {
      return fail;
    }
    previousSeq = raw.seq;
    entries.push({
      seq: raw.seq,
      action: raw.action as SecurityActionId,
      outcome: raw.outcome as SecurityOutcomeId,
      actor: raw.actor,
      target: raw.target,
      created_at: raw.created_at,
    });
  }
  if (typeof input.truncated !== 'boolean') {
    return fail;
  }
  if (input.truncated !== (entries.length === SECURITY_MAX_ENTRIES)) {
    return fail;
  }
  return {
    ok: true,
    value: {
      schema_version: SECURITY_VIEW_CONTRACT_VERSION,
      project_id: input.project_id,
      captured_at: capturedAt,
      truncated: input.truncated,
      entries,
    },
  };
}

export interface SecurityEntryRow {
  seq: number;
  action: SecurityActionId;
  actionLabel: string;
  outcome: SecurityOutcomeId;
  outcomeLabel: string;
  outcomeIcon: string;
  actor: string;
  target: string;
  createdAt: number;
}

export interface SecurityCategoryRow {
  id: SecurityCategoryId;
  label: string;
  count: number;
  entries: SecurityEntryRow[];
  truncated: boolean;
}

export interface SecurityView {
  capturedAt: number;
  entryCount: number;
  truncated: boolean;
  categories: SecurityCategoryRow[];
}

function entryViewRow(entry: SecurityEntry): SecurityEntryRow {
  return {
    seq: entry.seq,
    action: entry.action,
    actionLabel: SECURITY_ACTION_LABELS[entry.action],
    outcome: entry.outcome,
    outcomeLabel: SECURITY_OUTCOME_LABELS[entry.outcome],
    outcomeIcon: SECURITY_OUTCOME_ICONS[entry.outcome],
    actor: entry.actor,
    target: entry.target,
    createdAt: entry.created_at,
  };
}

export function buildSecurityView(model: SecurityReadModel): SecurityView {
  const categories: SecurityCategoryRow[] = SECURITY_CATEGORY_ORDER.map((id) => {
    const actions = SECURITY_CATEGORY_ACTIONS[id];
    const matching = model.entries.filter((entry) => actions.includes(entry.action));
    const recent = matching.slice(-SECURITY_MAX_CATEGORY_ENTRIES).reverse();
    return {
      id,
      label: SECURITY_CATEGORY_LABELS[id],
      count: matching.length,
      entries: recent.map(entryViewRow),
      truncated: matching.length > SECURITY_MAX_CATEGORY_ENTRIES,
    };
  });
  return {
    capturedAt: model.captured_at,
    entryCount: model.entries.length,
    truncated: model.truncated,
    categories,
  };
}
