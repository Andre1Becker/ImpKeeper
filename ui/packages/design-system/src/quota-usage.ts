/**
 * WP12 Round 29 subscription plan-quota usage formatter and fixture model
 * display shape.
 *
 * The pure helpers validate the accepted WP13 product API quota-usage read
 * shape fail-closed and turn recorded account plan-window snapshots into the
 * compact `quota usage` chip text, Q30 threshold stage and detail fields.
 * They read no clock, network, credential or payload free text and never
 * mutate their inputs.
 */

import { type ParseResult } from './events';
import { LIVE_PRODUCT_API_CONTRACT_VERSION } from './live';

export const QUOTA_USAGE_PAYLOAD_INVALID = 'interface_quota_usage_payload';
export const MODEL_DISPLAY_INVALID = 'interface_fixture_model_display';

export const QUOTA_USAGE_RESPONSE_KEYS = [
  'contract_version',
  'project_id',
  'snapshots',
  'truncated',
] as const;

export const QUOTA_USAGE_SNAPSHOT_KEYS = [
  'scope',
  'scope_ref',
  'window',
  'window_label',
  'label',
  'limit_value',
  'used_value',
  'reset_at',
  'recorded_at',
] as const;

export const QUOTA_USAGE_SCOPES = [
  'global',
  'provider',
  'account',
  'project',
  'task',
  'subagent',
  'optimization',
  'daily',
  'monthly',
] as const;
export type QuotaUsageScope = (typeof QUOTA_USAGE_SCOPES)[number];

export const QUOTA_USAGE_WINDOWS = [
  'request',
  'token',
  'concurrency',
  'model',
  'account',
  'daily',
  'session',
  'weekly',
  'subscription',
] as const;
export type QuotaUsageWindow = (typeof QUOTA_USAGE_WINDOWS)[number];

/** Deterministic display order; the first two current windows stay compact. */
export const QUOTA_USAGE_WINDOW_DISPLAY_ORDER = [
  'session',
  'weekly',
  'subscription',
  'daily',
  'account',
  'model',
  'token',
  'request',
  'concurrency',
] as const;

export const QUOTA_USAGE_LABELS = ['reported', 'calculated', 'estimated', 'unknown'] as const;
export type QuotaUsageLabel = (typeof QUOTA_USAGE_LABELS)[number];

export const QUOTA_USAGE_LIMIT = 256;
export const QUOTA_USAGE_PERCENT_LIMIT = 10_000;
export const QUOTA_USAGE_SCOPE_REF_MAX_CHARS = 128;
export const QUOTA_USAGE_WINDOW_LABEL_MAX_CHARS = 16;
export const QUOTA_USAGE_WINDOW_LABEL_PATTERN = /^[A-Za-z0-9_-]{1,16}$/;
export const QUOTA_USAGE_SCOPE_REF_PATTERN = /^[A-Za-z0-9_.:-]{1,128}$/;
export const QUOTA_USAGE_PRODUCT_API_CONTRACT_VERSION = LIVE_PRODUCT_API_CONTRACT_VERSION;

/** Round 3 Q30 thresholds, mirrored from `synapbench_core::quota`. */
export const QUOTA_USAGE_THRESHOLD_ALTERNATIVES_PERCENT = 65;
export const QUOTA_USAGE_THRESHOLD_CHECKPOINT_PERCENT = 80;
export const QUOTA_USAGE_THRESHOLD_MOVE_NEW_WORK_PERCENT = 90;
export const QUOTA_USAGE_THRESHOLD_EXHAUSTED_PERCENT = 100;
export const QUOTA_USAGE_THRESHOLDS = [
  QUOTA_USAGE_THRESHOLD_ALTERNATIVES_PERCENT,
  QUOTA_USAGE_THRESHOLD_CHECKPOINT_PERCENT,
  QUOTA_USAGE_THRESHOLD_MOVE_NEW_WORK_PERCENT,
  QUOTA_USAGE_THRESHOLD_EXHAUSTED_PERCENT,
] as const;

export const QUOTA_USAGE_TONES = [
  'normal',
  'prepare_alternatives',
  'prepare_checkpoint',
  'move_new_work',
  'exhausted',
] as const;
export type QuotaTone = (typeof QUOTA_USAGE_TONES)[number];

export const QUOTA_USAGE_TONE_LABELS: Record<QuotaTone, string> = {
  normal: 'Below thresholds',
  prepare_alternatives: 'Prepare alternatives',
  prepare_checkpoint: 'Prepare checkpoint',
  move_new_work: 'Move new work',
  exhausted: 'Exhausted',
};

export const QUOTA_USAGE_TONE_ICONS: Record<QuotaTone, string> = {
  normal: 'ph-gauge',
  prepare_alternatives: 'ph-warning',
  prepare_checkpoint: 'ph-warning',
  move_new_work: 'ph-warning-circle',
  exhausted: 'ph-prohibit',
};

export const QUOTA_USAGE_SOURCE_LABELS: Record<QuotaUsageLabel, string> = {
  reported: 'Reported',
  calculated: 'Calculated',
  estimated: 'Estimated',
  unknown: 'Unknown',
};

export const QUOTA_USAGE_SOURCE_DESCRIPTIONS: Record<QuotaUsageLabel, string> = {
  reported: 'Provider-reported plan usage',
  calculated: 'Calculated from local token accounting against a configured plan limit',
  estimated: 'Estimated plan usage',
  unknown: 'No plan usage measurement recorded',
};

export const QUOTA_USAGE_STATUS_LABELS = {
  current: 'Current',
  stale: 'Stale snapshot · not current',
  expired: 'Reset passed · not current',
  unknown: 'Quota unknown',
} as const;

export const QUOTA_USAGE_UNKNOWN_TEXT = 'quota unknown';
export const QUOTA_USAGE_STALE_TEXT = 'quota stale';
export const QUOTA_USAGE_RESET_PASSED_TEXT = 'quota reset passed';
export const QUOTA_USAGE_IMPRECISE_NOTE = 'Plan quota usage is approximate and may be imprecise.';
export const QUOTA_USAGE_STALE_AFTER_SECONDS = 900;
export const QUOTA_USAGE_COMPACT_WINDOW_LIMIT = 2;
export const QUOTA_USAGE_MAX_TIMESTAMP_SECONDS = 253_402_300_799;

export interface QuotaUsageSnapshot {
  scope: QuotaUsageScope;
  scope_ref: string;
  window: QuotaUsageWindow;
  window_label: string | null;
  label: QuotaUsageLabel;
  limit_value: number | null;
  used_value: number | null;
  reset_at: number | null;
  recorded_at: number;
}

export interface QuotaUsageResponse {
  contract_version: number;
  project_id: string;
  snapshots: QuotaUsageSnapshot[];
  truncated: boolean;
}

export const MODEL_DISPLAY_ROUTE_CLASSES = ['subscription', 'api_key'] as const;
export type ModelDisplayRouteClass = (typeof MODEL_DISPLAY_ROUTE_CLASSES)[number];

export const MODEL_DISPLAY_ROUTE_CLASS_LABELS: Record<ModelDisplayRouteClass, string> = {
  subscription: 'Subscription',
  api_key: 'API key',
};

export const MODEL_DISPLAY_ACCOUNTS_MAX = 16;
export const MODEL_DISPLAY_TEXT_MAX_CHARS = 128;

export interface ModelDisplayAccount {
  id: string;
  label: string;
  provider: string;
  model: string;
  routeClass: ModelDisplayRouteClass;
  priceLabel: string | null;
}

export interface ModelDisplayFixture {
  referenceUnixSeconds: number;
  accounts: ModelDisplayAccount[];
  activeAccountId: string;
  quotaUsage: QuotaUsageResponse | null;
}

export type QuotaSnapshotStatus = 'current' | 'stale' | 'expired' | 'unknown';
export type QuotaUsageState = 'usage' | 'unknown' | 'stale' | 'expired';
export type QuotaResetState = 'none' | 'future' | 'passed';

export interface QuotaUsageWindowView {
  snapshot: QuotaUsageSnapshot;
  windowText: string;
  label: QuotaUsageLabel;
  sourceLabel: string;
  sourceDescription: string;
  status: QuotaSnapshotStatus;
  statusLabel: string;
  percentTenths: number | null;
  percentText: string | null;
  compactText: string | null;
  tone: QuotaTone | null;
  toneLabel: string | null;
  toneIcon: string | null;
  recordedAtText: string;
  resetAtText: string | null;
  resetState: QuotaResetState;
}

export interface QuotaUsageSummary {
  state: QuotaUsageState;
  compactText: string;
  compactWindows: QuotaUsageWindowView[];
  windows: QuotaUsageWindowView[];
  highestTone: QuotaTone | null;
  accessibleLabel: string;
  impreciseNote: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function hasExactKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  const actual = Object.keys(value);
  return (
    actual.length === keys.length &&
    keys.every((key) => Object.prototype.hasOwnProperty.call(value, key))
  );
}

function isSafeInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value);
}

function isNonNegativeSafeInteger(value: unknown): value is number {
  return isSafeInteger(value) && value >= 0;
}

function isPositiveSafeInteger(value: unknown): value is number {
  return isSafeInteger(value) && value > 0;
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

function isBoundedDisplayText(value: unknown, max: number): value is string {
  if (typeof value !== 'string' || hasControlCharacters(value)) {
    return false;
  }
  const points = Array.from(value).length;
  return points > 0 && points <= max;
}

function isQuotaScope(value: unknown): value is QuotaUsageScope {
  return typeof value === 'string' && (QUOTA_USAGE_SCOPES as readonly string[]).includes(value);
}

function isQuotaWindow(value: unknown): value is QuotaUsageWindow {
  return typeof value === 'string' && (QUOTA_USAGE_WINDOWS as readonly string[]).includes(value);
}

function isQuotaLabel(value: unknown): value is QuotaUsageLabel {
  return typeof value === 'string' && (QUOTA_USAGE_LABELS as readonly string[]).includes(value);
}

export function parseQuotaUsageSnapshot(input: unknown): ParseResult<QuotaUsageSnapshot> {
  if (!isRecord(input) || !hasExactKeys(input, QUOTA_USAGE_SNAPSHOT_KEYS)) {
    return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
  }
  if (
    !isQuotaScope(input.scope) ||
    !isQuotaWindow(input.window) ||
    !isQuotaLabel(input.label) ||
    typeof input.scope_ref !== 'string' ||
    !QUOTA_USAGE_SCOPE_REF_PATTERN.test(input.scope_ref) ||
    !isNonNegativeSafeInteger(input.recorded_at)
  ) {
    return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
  }
  const windowLabelOk =
    input.window_label === null ||
    (typeof input.window_label === 'string' &&
      input.window_label.length <= QUOTA_USAGE_WINDOW_LABEL_MAX_CHARS &&
      QUOTA_USAGE_WINDOW_LABEL_PATTERN.test(input.window_label));
  if (!windowLabelOk) {
    return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
  }
  if (input.label === 'unknown') {
    if (input.limit_value !== null || input.used_value !== null || input.reset_at !== null) {
      return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
    }
    return {
      ok: true,
      value: {
        scope: input.scope,
        scope_ref: input.scope_ref,
        window: input.window,
        window_label: input.window_label as string | null,
        label: 'unknown',
        limit_value: null,
        used_value: null,
        reset_at: null,
        recorded_at: input.recorded_at,
      },
    };
  }
  if (
    !isPositiveSafeInteger(input.limit_value) ||
    !isNonNegativeSafeInteger(input.used_value) ||
    !(input.reset_at === null || (isPositiveSafeInteger(input.reset_at) && input.reset_at > 0))
  ) {
    return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
  }
  return {
    ok: true,
    value: {
      scope: input.scope,
      scope_ref: input.scope_ref,
      window: input.window,
      window_label: input.window_label as string | null,
      label: input.label,
      limit_value: input.limit_value,
      used_value: input.used_value,
      reset_at: input.reset_at as number | null,
      recorded_at: input.recorded_at,
    },
  };
}

function quotaSnapshotIdentity(snapshot: QuotaUsageSnapshot): string {
  return `${snapshot.scope}\u0000${snapshot.scope_ref}\u0000${snapshot.window}`;
}

export function parseQuotaUsageResponse(input: unknown): ParseResult<QuotaUsageResponse> {
  if (!isRecord(input) || !hasExactKeys(input, QUOTA_USAGE_RESPONSE_KEYS)) {
    return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
  }
  if (input.contract_version !== QUOTA_USAGE_PRODUCT_API_CONTRACT_VERSION) {
    return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
  }
  if (
    !isBoundedDisplayText(input.project_id, QUOTA_USAGE_SCOPE_REF_MAX_CHARS) ||
    !Array.isArray(input.snapshots) ||
    input.snapshots.length > QUOTA_USAGE_LIMIT ||
    typeof input.truncated !== 'boolean'
  ) {
    return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
  }
  if (input.truncated && input.snapshots.length !== QUOTA_USAGE_LIMIT) {
    return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
  }
  const snapshots: QuotaUsageSnapshot[] = [];
  const seenKeys = new Set<string>();
  for (const raw of input.snapshots) {
    const parsed = parseQuotaUsageSnapshot(raw);
    if (!parsed.ok) {
      return parsed;
    }
    const identity = quotaSnapshotIdentity(parsed.value);
    if (seenKeys.has(identity)) {
      return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
    }
    seenKeys.add(identity);
    snapshots.push(parsed.value);
  }
  return {
    ok: true,
    value: {
      contract_version: input.contract_version,
      project_id: input.project_id,
      snapshots,
      truncated: input.truncated,
    },
  };
}

export function formatQuotaTimestamp(unixSeconds: number): string {
  if (!isNonNegativeSafeInteger(unixSeconds) || unixSeconds > QUOTA_USAGE_MAX_TIMESTAMP_SECONDS) {
    return 'Unknown time';
  }
  const date = new Date(unixSeconds * 1000);
  if (Number.isNaN(date.getTime())) {
    return 'Unknown time';
  }
  const year = String(date.getUTCFullYear()).padStart(4, '0');
  const month = String(date.getUTCMonth() + 1).padStart(2, '0');
  const day = String(date.getUTCDate()).padStart(2, '0');
  const hours = String(date.getUTCHours()).padStart(2, '0');
  const minutes = String(date.getUTCMinutes()).padStart(2, '0');
  return `${year}-${month}-${day} ${hours}:${minutes} UTC`;
}

/**
 * Floored percent in tenths of a percent, capped at 100.0 % like the accepted
 * WP06 percent rule. Returns `null` for an `unknown` snapshot and never throws:
 * a limit that is not a positive safe integer or a used value that is not a
 * non-negative safe integer also returns `null` (the parser rejects those
 * shapes with `interface_quota_usage_payload` before display).
 */
export function quotaUsagePercentTenths(snapshot: QuotaUsageSnapshot): number | null {
  if (
    snapshot.label === 'unknown' ||
    !isPositiveSafeInteger(snapshot.limit_value) ||
    !isNonNegativeSafeInteger(snapshot.used_value)
  ) {
    return null;
  }
  const raw = Number((BigInt(snapshot.used_value) * 1000n) / BigInt(snapshot.limit_value));
  return Math.min(1000, Math.max(0, raw));
}

export function formatQuotaPercent(percentTenths: number): string {
  const tenths = Math.min(1000, Math.max(0, Math.floor(percentTenths)));
  if (tenths < 10) {
    return (tenths / 10).toFixed(1);
  }
  return String(Math.floor(tenths / 10));
}

export function quotaUsageTone(percentTenths: number): QuotaTone {
  const percent = Math.min(100, Math.max(0, Math.floor(percentTenths / 10)));
  if (percent >= QUOTA_USAGE_THRESHOLD_EXHAUSTED_PERCENT) {
    return 'exhausted';
  }
  if (percent >= QUOTA_USAGE_THRESHOLD_MOVE_NEW_WORK_PERCENT) {
    return 'move_new_work';
  }
  if (percent >= QUOTA_USAGE_THRESHOLD_CHECKPOINT_PERCENT) {
    return 'prepare_checkpoint';
  }
  if (percent >= QUOTA_USAGE_THRESHOLD_ALTERNATIVES_PERCENT) {
    return 'prepare_alternatives';
  }
  return 'normal';
}

export function quotaWindowText(snapshot: QuotaUsageSnapshot): string {
  return snapshot.window_label ?? snapshot.window;
}

export function quotaSnapshotsForAccount(
  snapshots: readonly QuotaUsageSnapshot[],
  accountRef: string,
): QuotaUsageSnapshot[] {
  return snapshots.filter(
    (snapshot) => snapshot.scope === 'account' && snapshot.scope_ref === accountRef,
  );
}

function quotaSnapshotStatus(
  snapshot: QuotaUsageSnapshot,
  referenceUnixSeconds: number,
): QuotaSnapshotStatus {
  if (
    snapshot.label === 'unknown' ||
    snapshot.limit_value === null ||
    snapshot.used_value === null
  ) {
    return 'unknown';
  }
  if (snapshot.reset_at !== null && snapshot.reset_at <= referenceUnixSeconds) {
    return 'expired';
  }
  // A recorded time ahead of the reference time is not trusted as current and
  // maps to the stale not-current state (never shown as a current percentage).
  if (
    snapshot.recorded_at > referenceUnixSeconds ||
    referenceUnixSeconds - snapshot.recorded_at > QUOTA_USAGE_STALE_AFTER_SECONDS
  ) {
    return 'stale';
  }
  return 'current';
}

function windowOrderIndex(window: QuotaUsageWindow): number {
  const index = (QUOTA_USAGE_WINDOW_DISPLAY_ORDER as readonly string[]).indexOf(window);
  return index === -1 ? QUOTA_USAGE_WINDOW_DISPLAY_ORDER.length : index;
}

function toneRank(tone: QuotaTone): number {
  return QUOTA_USAGE_TONES.indexOf(tone);
}

export function quotaUsageSummary(
  snapshotsInput: readonly unknown[],
  referenceUnixSeconds: number,
): ParseResult<QuotaUsageSummary> {
  if (!Array.isArray(snapshotsInput) || !isNonNegativeSafeInteger(referenceUnixSeconds)) {
    return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
  }
  const snapshots: QuotaUsageSnapshot[] = [];
  const seenKeys = new Set<string>();
  for (const raw of snapshotsInput) {
    const parsed = parseQuotaUsageSnapshot(raw);
    if (!parsed.ok) {
      return parsed;
    }
    const identity = quotaSnapshotIdentity(parsed.value);
    if (seenKeys.has(identity)) {
      return { ok: false, label: QUOTA_USAGE_PAYLOAD_INVALID };
    }
    seenKeys.add(identity);
    snapshots.push(parsed.value);
  }
  const sorted = snapshots
    .map((snapshot, index) => ({ snapshot, index }))
    .sort((left, right) => {
      const windowDelta =
        windowOrderIndex(left.snapshot.window) - windowOrderIndex(right.snapshot.window);
      return windowDelta !== 0 ? windowDelta : left.index - right.index;
    })
    .map((entry) => entry.snapshot);

  const windows: QuotaUsageWindowView[] = sorted.map((snapshot) => {
    const status = quotaSnapshotStatus(snapshot, referenceUnixSeconds);
    const percentTenths = quotaUsagePercentTenths(snapshot);
    const percentText = percentTenths === null ? null : formatQuotaPercent(percentTenths);
    const tone = percentTenths === null ? null : quotaUsageTone(percentTenths);
    const windowText = quotaWindowText(snapshot);
    const resetState: QuotaResetState =
      snapshot.reset_at === null
        ? 'none'
        : snapshot.reset_at <= referenceUnixSeconds
          ? 'passed'
          : 'future';
    return {
      snapshot,
      windowText,
      label: snapshot.label,
      sourceLabel: QUOTA_USAGE_SOURCE_LABELS[snapshot.label],
      sourceDescription: QUOTA_USAGE_SOURCE_DESCRIPTIONS[snapshot.label],
      status,
      statusLabel: QUOTA_USAGE_STATUS_LABELS[status],
      percentTenths,
      percentText,
      compactText:
        status === 'current' && percentText !== null ? `${percentText}% ${windowText} used` : null,
      tone,
      toneLabel: tone === null ? null : QUOTA_USAGE_TONE_LABELS[tone],
      toneIcon: tone === null ? null : QUOTA_USAGE_TONE_ICONS[tone],
      recordedAtText: formatQuotaTimestamp(snapshot.recorded_at),
      resetAtText: snapshot.reset_at === null ? null : formatQuotaTimestamp(snapshot.reset_at),
      resetState,
    };
  });

  const currentWindows = windows.filter(
    (window) => window.status === 'current' && window.compactText !== null,
  );
  const compactWindows = currentWindows.slice(0, QUOTA_USAGE_COMPACT_WINDOW_LIMIT);
  let state: QuotaUsageState;
  let compactText: string;
  if (compactWindows.length > 0) {
    state = 'usage';
    compactText = compactWindows.map((window) => window.compactText).join(' · ');
  } else if (windows.some((window) => window.status === 'expired')) {
    state = 'expired';
    compactText = QUOTA_USAGE_RESET_PASSED_TEXT;
  } else if (windows.some((window) => window.status === 'stale')) {
    state = 'stale';
    compactText = QUOTA_USAGE_STALE_TEXT;
  } else {
    state = 'unknown';
    compactText = QUOTA_USAGE_UNKNOWN_TEXT;
  }

  let highestTone: QuotaTone | null = null;
  for (const window of currentWindows) {
    if (
      window.tone !== null &&
      (highestTone === null || toneRank(window.tone) > toneRank(highestTone))
    ) {
      highestTone = window.tone;
    }
  }
  const stageLabels = Array.from(
    new Set(currentWindows.map((window) => window.toneLabel ?? QUOTA_USAGE_TONE_LABELS.normal)),
  ).join(', ');
  const accessibleLabel =
    state === 'usage'
      ? `Quota usage: ${compactText}. Stage: ${stageLabels}. ${QUOTA_USAGE_IMPRECISE_NOTE}`
      : `Quota usage: ${compactText}. ${QUOTA_USAGE_IMPRECISE_NOTE}`;

  return {
    ok: true,
    value: {
      state,
      compactText,
      compactWindows,
      windows,
      highestTone,
      accessibleLabel,
      impreciseNote: QUOTA_USAGE_IMPRECISE_NOTE,
    },
  };
}

export function parseModelDisplay(input: unknown): ParseResult<ModelDisplayFixture> {
  if (!isRecord(input)) {
    return { ok: false, label: MODEL_DISPLAY_INVALID };
  }
  const keys = Object.keys(input);
  if (
    keys.length !== 4 ||
    !['referenceUnixSeconds', 'accounts', 'activeAccountId', 'quotaUsage'].every((key) =>
      keys.includes(key),
    )
  ) {
    return { ok: false, label: MODEL_DISPLAY_INVALID };
  }
  if (
    !isNonNegativeSafeInteger(input.referenceUnixSeconds) ||
    !Array.isArray(input.accounts) ||
    input.accounts.length === 0 ||
    input.accounts.length > MODEL_DISPLAY_ACCOUNTS_MAX ||
    typeof input.activeAccountId !== 'string'
  ) {
    return { ok: false, label: MODEL_DISPLAY_INVALID };
  }
  const accounts: ModelDisplayAccount[] = [];
  const seenIds = new Set<string>();
  for (const raw of input.accounts) {
    if (!isRecord(raw)) {
      return { ok: false, label: MODEL_DISPLAY_INVALID };
    }
    const accountKeys = Object.keys(raw);
    const expected = ['id', 'label', 'provider', 'model', 'routeClass', 'priceLabel'];
    if (
      accountKeys.length !== expected.length ||
      !expected.every((key) => accountKeys.includes(key))
    ) {
      return { ok: false, label: MODEL_DISPLAY_INVALID };
    }
    if (
      typeof raw.id !== 'string' ||
      !QUOTA_USAGE_SCOPE_REF_PATTERN.test(raw.id) ||
      seenIds.has(raw.id) ||
      !isBoundedDisplayText(raw.label, MODEL_DISPLAY_TEXT_MAX_CHARS) ||
      !isBoundedDisplayText(raw.provider, MODEL_DISPLAY_TEXT_MAX_CHARS) ||
      !isBoundedDisplayText(raw.model, MODEL_DISPLAY_TEXT_MAX_CHARS) ||
      typeof raw.routeClass !== 'string' ||
      !(MODEL_DISPLAY_ROUTE_CLASSES as readonly string[]).includes(raw.routeClass)
    ) {
      return { ok: false, label: MODEL_DISPLAY_INVALID };
    }
    const routeClass = raw.routeClass as ModelDisplayRouteClass;
    if (routeClass === 'subscription') {
      if (raw.priceLabel !== null) {
        return { ok: false, label: MODEL_DISPLAY_INVALID };
      }
    } else if (!isBoundedDisplayText(raw.priceLabel, MODEL_DISPLAY_TEXT_MAX_CHARS)) {
      return { ok: false, label: MODEL_DISPLAY_INVALID };
    }
    seenIds.add(raw.id);
    accounts.push({
      id: raw.id,
      label: raw.label,
      provider: raw.provider,
      model: raw.model,
      routeClass,
      priceLabel: raw.priceLabel as string | null,
    });
  }
  if (!seenIds.has(input.activeAccountId)) {
    return { ok: false, label: MODEL_DISPLAY_INVALID };
  }
  let quotaUsage: QuotaUsageResponse | null = null;
  if (input.quotaUsage !== null) {
    const parsedUsage = parseQuotaUsageResponse(input.quotaUsage);
    if (!parsedUsage.ok) {
      return parsedUsage;
    }
    for (const snapshot of parsedUsage.value.snapshots) {
      if (snapshot.scope === 'account' && !seenIds.has(snapshot.scope_ref)) {
        return { ok: false, label: MODEL_DISPLAY_INVALID };
      }
    }
    quotaUsage = parsedUsage.value;
  }
  return {
    ok: true,
    value: {
      referenceUnixSeconds: input.referenceUnixSeconds,
      accounts,
      activeAccountId: input.activeAccountId,
      quotaUsage,
    },
  };
}
