/**
 * Live composer binding of the D11 per-task advisory recommendation preview
 * (beta U6 continued, interface contract 67): strict fail-closed client over
 * the accepted product API contract-version-32
 * `POST /api/v1/projects/{project}/recommendation/preview` route, which serves
 * the adaptive-routing-contract-3 `TaskAdvisoryRecommendation` record verbatim
 * inside a three-key wrapper. A preview writes nothing, makes no provider call
 * and never changes the composer selection; the composer selection fields are
 * a local selection only and are not transmitted by task submission.
 */
import { type ParseResult } from './events';
import {
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  LIVE_PAYLOAD_INVALID,
  isLiveProjectToken,
  isLiveTaskToken,
  parseLiveErrorResponse,
  validateLiveApiBase,
} from './live';

/** Adaptive routing contract version of the served record (`ADAPTIVE_ROUTING_CONTRACT_VERSION`). */
export const LIVE_RECOMMENDATION_CONTRACT_VERSION = 3;
/** Record version of the served record (`RECOMMENDATION_VERSION`). */
export const LIVE_RECOMMENDATION_RECOMMENDATION_VERSION = 1;
/** Mirrors `PRODUCT_RECOMMENDATION_MAX_BODY_BYTES`. */
export const LIVE_RECOMMENDATION_MAX_BODY_BYTES = 32768;
/** Mirrors `PRODUCT_RECOMMENDATION_MAX_CANDIDATES` (bound to `MAX_ADAPTIVE_ROUTES = 64`). */
export const LIVE_RECOMMENDATION_MAX_CANDIDATES = 64;
/** Mirrors `MAX_ADAPTIVE_ROUTES`: alternates keep at most 63 entries (ranks 2..n). */
export const LIVE_RECOMMENDATION_MAX_ALTERNATES = 63;
/** Mirrors `MAX_ADAPTIVE_ROUTES`: excluded routes keep at most 64 entries. */
export const LIVE_RECOMMENDATION_MAX_EXCLUDED = 64;
/** Local refusal labels of the preview request builder (never wire labels). */
export const LIVE_RECOMMENDATION_REQUEST_INVALID = 'recommendation_request_invalid';
export const LIVE_RECOMMENDATION_SELECTION_INVALID = 'recommendation_selection_invalid';
export const LIVE_RECOMMENDATION_TASK_ID_INVALID = 'recommendation_task_id_invalid';

export const LIVE_RECOMMENDATION_RESPONSE_KEYS = [
  'contract_version',
  'project_id',
  'recommendation',
] as const;

export const LIVE_RECOMMENDATION_RECORD_KEYS = [
  'contract_version',
  'recommendation_version',
  'task_id',
  'workload_class',
  'basis',
  'evidence_class',
  'route_mode',
  'outcome',
  'selection_source',
  'manual_selection_wins',
  'recommended',
  'manual_selection',
  'alternates',
  'excluded',
  'estimated_cost_micros',
  'estimated_tokens',
  'estimate_evidence_class',
] as const;

export const LIVE_RECOMMENDATION_PICK_KEYS = [
  'provider',
  'account_id',
  'model',
  'model_version',
  'effort',
  'route_class',
  'reason',
  'effort_rationale',
] as const;

export const LIVE_RECOMMENDATION_MANUAL_KEYS = ['provider', 'model', 'effort'] as const;

export const LIVE_RECOMMENDATION_ALTERNATE_KEYS = [
  'rank',
  'provider',
  'account_id',
  'model',
  'model_version',
  'effort',
  'route_class',
  'quality_tier',
  'cost_micros',
  'quota_stage',
] as const;

export const LIVE_RECOMMENDATION_EXCLUDED_KEYS = [
  'provider',
  'account_id',
  'model',
  'model_version',
  'effort',
  'route_class',
  'reasons',
] as const;

export const LIVE_RECOMMENDATION_BASIS_LABELS = ['rule_based', 'history_based', 'mixed'] as const;
export type LiveRecommendationBasis = (typeof LIVE_RECOMMENDATION_BASIS_LABELS)[number];

export const LIVE_RECOMMENDATION_EVIDENCE_CLASSES = [
  'unknown',
  'preliminary',
  'developing',
  'established',
  'stale',
] as const;
export type LiveRecommendationEvidenceClass = (typeof LIVE_RECOMMENDATION_EVIDENCE_CLASSES)[number];

export const LIVE_RECOMMENDATION_ROUTE_MODES = [
  'automatic',
  'quality',
  'balanced',
  'economy',
  'subscription_first',
  'local_first',
  'manual',
  'pinned',
] as const;
export type LiveRecommendationRouteMode = (typeof LIVE_RECOMMENDATION_ROUTE_MODES)[number];

export const LIVE_RECOMMENDATION_OUTCOMES = ['recommended', 'no_candidate'] as const;
export type LiveRecommendationOutcome = (typeof LIVE_RECOMMENDATION_OUTCOMES)[number];

export const LIVE_RECOMMENDATION_SELECTION_SOURCES = [
  'recommendation',
  'manual_selection',
  'pinned',
  'none',
] as const;
export type LiveRecommendationSelectionSource =
  (typeof LIVE_RECOMMENDATION_SELECTION_SOURCES)[number];

export const LIVE_RECOMMENDATION_EFFORT_LABELS = [
  'minimal',
  'low',
  'medium',
  'high',
  'extra_high',
  'adaptive',
] as const;
export type LiveRecommendationEffort = (typeof LIVE_RECOMMENDATION_EFFORT_LABELS)[number];

export const LIVE_RECOMMENDATION_REASON_LABELS = [
  'pinned_route',
  'history_evidence',
  'rule_automatic_preference',
  'rule_quality_fit',
  'rule_lower_cost',
] as const;
export type LiveRecommendationReason = (typeof LIVE_RECOMMENDATION_REASON_LABELS)[number];

export const LIVE_RECOMMENDATION_EFFORT_RATIONALES = [
  'configured_route_effort',
  'effort_unknown',
] as const;
export type LiveRecommendationEffortRationale =
  (typeof LIVE_RECOMMENDATION_EFFORT_RATIONALES)[number];

export const LIVE_RECOMMENDATION_ROUTE_CLASSES = ['official', 'experimental'] as const;
export type LiveRecommendationRouteClass = (typeof LIVE_RECOMMENDATION_ROUTE_CLASSES)[number];

export const LIVE_RECOMMENDATION_QUOTA_STAGES = [
  'normal',
  'prepare_alternatives',
  'prepare_checkpoint',
  'move_new_work',
  'exhausted',
] as const;
export type LiveRecommendationQuotaStage = (typeof LIVE_RECOMMENDATION_QUOTA_STAGES)[number];

/** Fixed 17-label exclusion vocabulary in fixed order (`FIXED_EXCLUSION_REASONS`). */
export const LIVE_RECOMMENDATION_EXCLUSION_REASONS = [
  'policy_local_only',
  'provider_not_allowed',
  'pin_required',
  'pinned_mismatch',
  'consent_required',
  'experimental_not_opted_in',
  'manual_selection_required',
  'capability_tools',
  'capability_structured',
  'context_too_small',
  'unavailable',
  'breaker_open',
  'persistent_fault',
  'paid_fallback_not_authorized',
  'budget_insufficient',
  'disclosure_not_allowed',
  'quota_exhausted',
] as const;

export interface LiveRecommendationPick {
  provider: string;
  account_id: string;
  model: string;
  model_version: string;
  effort: LiveRecommendationEffort | null;
  route_class: LiveRecommendationRouteClass;
  reason: LiveRecommendationReason;
  effort_rationale: LiveRecommendationEffortRationale;
}

export interface LiveRecommendationManualSelection {
  provider: string;
  model: string;
  effort: LiveRecommendationEffort | null;
}

export interface LiveRecommendationAlternate {
  rank: number;
  provider: string;
  account_id: string;
  model: string;
  model_version: string;
  effort: LiveRecommendationEffort | null;
  route_class: LiveRecommendationRouteClass;
  quality_tier: number;
  cost_micros: number;
  quota_stage: LiveRecommendationQuotaStage;
}

export interface LiveRecommendationExcluded {
  provider: string;
  account_id: string;
  model: string;
  model_version: string;
  effort: LiveRecommendationEffort | null;
  route_class: LiveRecommendationRouteClass;
  reasons: string[];
}

export interface LiveRecommendationRecord {
  contract_version: number;
  recommendation_version: number;
  task_id: string;
  workload_class: string;
  basis: LiveRecommendationBasis;
  evidence_class: LiveRecommendationEvidenceClass;
  route_mode: LiveRecommendationRouteMode;
  outcome: LiveRecommendationOutcome;
  selection_source: LiveRecommendationSelectionSource;
  manual_selection_wins: true;
  recommended: LiveRecommendationPick | null;
  manual_selection: LiveRecommendationManualSelection | null;
  alternates: LiveRecommendationAlternate[];
  excluded: LiveRecommendationExcluded[];
  estimated_cost_micros: number | null;
  estimated_tokens: number | null;
  estimate_evidence_class: LiveRecommendationEvidenceClass;
}

export interface LiveRecommendationResponse {
  contract_version: number;
  project_id: string;
  recommendation: LiveRecommendationRecord;
}

export interface LiveComposerSelection {
  provider: string;
  model: string;
  effort: string;
}

export type LiveRecommendationResult<T> = { ok: true; value: T } | { ok: false; label: string };

const RECOMMENDATION_TOKEN = /^[A-Za-z0-9_.:-]+$/;
const PREVIEW_INPUT_KEYS = [
  'candidates',
  'requirements',
  'strategy_enabled',
  'workload_class',
  'estimate',
] as const;

function isRecord(input: unknown): input is Record<string, unknown> {
  return typeof input === 'object' && input !== null && !Array.isArray(input);
}

function exactKeys(input: Record<string, unknown>, keys: readonly string[]): boolean {
  const own = Object.keys(input);
  return own.length === keys.length && keys.every((key) => Object.hasOwn(input, key));
}

function isTokenAtMost(value: unknown, maxChars: number): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    value.length <= maxChars &&
    RECOMMENDATION_TOKEN.test(value)
  );
}

function isSafeNonNegativeInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function isU8(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 && value <= 255;
}

function isEffortLabel(value: unknown): value is LiveRecommendationEffort {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_EFFORT_LABELS as readonly string[]).includes(value)
  );
}

function isRouteClass(value: unknown): value is LiveRecommendationRouteClass {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_ROUTE_CLASSES as readonly string[]).includes(value)
  );
}

function isQuotaStage(value: unknown): value is LiveRecommendationQuotaStage {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_QUOTA_STAGES as readonly string[]).includes(value)
  );
}

function isReasonLabel(value: unknown): value is LiveRecommendationReason {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_REASON_LABELS as readonly string[]).includes(value)
  );
}

function isEffortRationale(value: unknown): value is LiveRecommendationEffortRationale {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_EFFORT_RATIONALES as readonly string[]).includes(value)
  );
}

function isBasisLabel(value: unknown): value is LiveRecommendationBasis {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_BASIS_LABELS as readonly string[]).includes(value)
  );
}

function isEvidenceClass(value: unknown): value is LiveRecommendationEvidenceClass {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_EVIDENCE_CLASSES as readonly string[]).includes(value)
  );
}

function isRouteModeLabel(value: unknown): value is LiveRecommendationRouteMode {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_ROUTE_MODES as readonly string[]).includes(value)
  );
}

function isOutcomeLabel(value: unknown): value is LiveRecommendationOutcome {
  return (
    typeof value === 'string' && (LIVE_RECOMMENDATION_OUTCOMES as readonly string[]).includes(value)
  );
}

function isSelectionSourceLabel(value: unknown): value is LiveRecommendationSelectionSource {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_SELECTION_SOURCES as readonly string[]).includes(value)
  );
}

function isExclusionReason(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    (LIVE_RECOMMENDATION_EXCLUSION_REASONS as readonly string[]).includes(value)
  );
}

/** Valid route identity: provider 1..=64, account/model 1..=128, model_version/effort 1..=64 tokens. */
function parseIdentity(input: Record<string, unknown>): {
  provider: string;
  account_id: string;
  model: string;
  model_version: string;
  effort: LiveRecommendationEffort | null;
  route_class: LiveRecommendationRouteClass;
} | null {
  if (
    !isTokenAtMost(input.provider, 64) ||
    !isTokenAtMost(input.account_id, 128) ||
    !isTokenAtMost(input.model, 128) ||
    !isTokenAtMost(input.model_version, 64)
  ) {
    return null;
  }
  let effort: LiveRecommendationEffort | null;
  if (input.effort === null) {
    effort = null;
  } else if (isEffortLabel(input.effort)) {
    effort = input.effort;
  } else {
    return null;
  }
  if (!isRouteClass(input.route_class)) {
    return null;
  }
  return {
    provider: input.provider,
    account_id: input.account_id,
    model: input.model,
    model_version: input.model_version,
    effort,
    route_class: input.route_class,
  };
}

function parseReasons(input: unknown): string[] | null {
  if (!Array.isArray(input) || input.length === 0) {
    return null;
  }
  const reasons: string[] = [];
  let previous = -1;
  for (const reason of input) {
    if (!isExclusionReason(reason)) {
      return null;
    }
    const index = (LIVE_RECOMMENDATION_EXCLUSION_REASONS as readonly string[]).indexOf(reason);
    if (index <= previous) {
      return null;
    }
    previous = index;
    reasons.push(reason);
  }
  return reasons;
}

function parsePick(input: unknown): LiveRecommendationPick | null {
  if (!isRecord(input) || !exactKeys(input, LIVE_RECOMMENDATION_PICK_KEYS)) {
    return null;
  }
  const identity = parseIdentity(input);
  if (identity === null) {
    return null;
  }
  if (!isReasonLabel(input.reason) || !isEffortRationale(input.effort_rationale)) {
    return null;
  }
  return {
    ...identity,
    reason: input.reason,
    effort_rationale: input.effort_rationale,
  };
}

function parseManualSelection(input: unknown): LiveRecommendationManualSelection | null {
  if (!isRecord(input) || !exactKeys(input, LIVE_RECOMMENDATION_MANUAL_KEYS)) {
    return null;
  }
  if (!isTokenAtMost(input.provider, 64) || !isTokenAtMost(input.model, 128)) {
    return null;
  }
  let effort: LiveRecommendationEffort | null;
  if (input.effort === null) {
    effort = null;
  } else if (isEffortLabel(input.effort)) {
    effort = input.effort;
  } else {
    return null;
  }
  return { provider: input.provider, model: input.model, effort };
}

function parseAlternate(input: unknown, expectedRank: number): LiveRecommendationAlternate | null {
  if (!isRecord(input) || !exactKeys(input, LIVE_RECOMMENDATION_ALTERNATE_KEYS)) {
    return null;
  }
  if (input.rank !== expectedRank || !isSafeNonNegativeInteger(input.rank)) {
    return null;
  }
  const identity = parseIdentity(input);
  if (identity === null) {
    return null;
  }
  if (!isU8(input.quality_tier) || !isSafeNonNegativeInteger(input.cost_micros)) {
    return null;
  }
  if (!isQuotaStage(input.quota_stage)) {
    return null;
  }
  return {
    rank: expectedRank,
    ...identity,
    quality_tier: input.quality_tier,
    cost_micros: input.cost_micros,
    quota_stage: input.quota_stage,
  };
}

function parseExcluded(input: unknown): LiveRecommendationExcluded | null {
  if (!isRecord(input) || !exactKeys(input, LIVE_RECOMMENDATION_EXCLUDED_KEYS)) {
    return null;
  }
  const identity = parseIdentity(input);
  if (identity === null) {
    return null;
  }
  const reasons = parseReasons(input.reasons);
  if (reasons === null) {
    return null;
  }
  return { ...identity, reasons };
}

/** Six-field route identity tuple in the Rust compare order (effort absent sorts as the empty string). */
function identityTuple(route: {
  provider: string;
  account_id: string;
  model: string;
  model_version: string;
  effort: string | null;
  route_class: string;
}): string[] {
  return [
    route.provider,
    route.account_id,
    route.model,
    route.model_version,
    route.effort ?? '',
    route.route_class,
  ];
}

function compareIdentity(left: string[], right: string[]): number {
  for (let index = 0; index < 6; index += 1) {
    if (left[index]! < right[index]!) {
      return -1;
    }
    if (left[index]! > right[index]!) {
      return 1;
    }
  }
  return 0;
}

function sameIdentity(left: string[], right: string[]): boolean {
  return compareIdentity(left, right) === 0;
}

/** `expected_recommendation_reason` derivation from route mode and basis. */
export function expectedRecommendationReason(
  routeMode: LiveRecommendationRouteMode,
  basis: LiveRecommendationBasis,
): LiveRecommendationReason {
  if (routeMode === 'pinned') {
    return 'pinned_route';
  }
  if (basis === 'history_based' || basis === 'mixed') {
    return 'history_evidence';
  }
  if (routeMode === 'automatic') {
    return 'rule_automatic_preference';
  }
  if (routeMode === 'economy' || routeMode === 'manual') {
    return 'rule_lower_cost';
  }
  return 'rule_quality_fit';
}

function validEstimate(
  evidenceClass: LiveRecommendationEvidenceClass,
  cost: unknown,
  tokens: unknown,
): { cost: number | null; tokens: number | null } | null {
  const validCost = cost === null || isSafeNonNegativeInteger(cost);
  const validTokens = tokens === null || isSafeNonNegativeInteger(tokens);
  if (!validCost || !validTokens) {
    return null;
  }
  const hasCost = cost !== null;
  const hasTokens = tokens !== null;
  if (evidenceClass === 'unknown') {
    if (hasCost || hasTokens) {
      return null;
    }
  } else if (!hasCost && !hasTokens) {
    return null;
  }
  return {
    cost: cost === null ? null : (cost as number),
    tokens: tokens === null ? null : (tokens as number),
  };
}

function parseRecommendationRecord(
  input: unknown,
  expectedTaskId: string,
): ParseResult<LiveRecommendationRecord> {
  const fail = { ok: false as const, label: LIVE_PAYLOAD_INVALID };
  if (!isRecord(input) || !exactKeys(input, LIVE_RECOMMENDATION_RECORD_KEYS)) {
    return fail;
  }
  if (
    input.contract_version !== LIVE_RECOMMENDATION_CONTRACT_VERSION ||
    input.recommendation_version !== LIVE_RECOMMENDATION_RECOMMENDATION_VERSION
  ) {
    return fail;
  }
  if (!isTokenAtMost(input.task_id, 128) || input.task_id !== expectedTaskId) {
    return fail;
  }
  if (!isTokenAtMost(input.workload_class, 128)) {
    return fail;
  }
  if (
    !isBasisLabel(input.basis) ||
    !isEvidenceClass(input.evidence_class) ||
    !isRouteModeLabel(input.route_mode) ||
    !isOutcomeLabel(input.outcome) ||
    !isSelectionSourceLabel(input.selection_source)
  ) {
    return fail;
  }
  if (input.manual_selection_wins !== true) {
    return fail;
  }
  let manual: LiveRecommendationManualSelection | null = null;
  if (input.manual_selection !== null) {
    manual = parseManualSelection(input.manual_selection);
    if (manual === null) {
      return fail;
    }
  }
  if (!isEvidenceClass(input.estimate_evidence_class)) {
    return fail;
  }
  const estimates = validEstimate(
    input.estimate_evidence_class,
    input.estimated_cost_micros,
    input.estimated_tokens,
  );
  if (estimates === null) {
    return fail;
  }
  if (
    !Array.isArray(input.alternates) ||
    input.alternates.length > LIVE_RECOMMENDATION_MAX_ALTERNATES
  ) {
    return fail;
  }
  if (!Array.isArray(input.excluded) || input.excluded.length > LIVE_RECOMMENDATION_MAX_EXCLUDED) {
    return fail;
  }
  const basis = input.basis;
  const evidenceClass = input.evidence_class;
  const routeMode = input.route_mode;
  const outcome = input.outcome;
  const selectionSource = input.selection_source;
  const alternates: LiveRecommendationAlternate[] = [];
  const excluded: LiveRecommendationExcluded[] = [];
  if (outcome === 'no_candidate') {
    if (
      input.recommended !== null ||
      manual !== null ||
      input.alternates.length !== 0 ||
      selectionSource !== 'none' ||
      basis !== 'rule_based' ||
      evidenceClass !== 'unknown'
    ) {
      return fail;
    }
    let previous: string[] | null = null;
    for (const row of input.excluded) {
      const route = parseExcluded(row);
      if (route === null) {
        return fail;
      }
      const identity = identityTuple(route);
      if (previous !== null && compareIdentity(previous, identity) >= 0) {
        return fail;
      }
      previous = identity;
      excluded.push(route);
    }
    return {
      ok: true,
      value: {
        contract_version: LIVE_RECOMMENDATION_CONTRACT_VERSION,
        recommendation_version: LIVE_RECOMMENDATION_RECOMMENDATION_VERSION,
        task_id: input.task_id,
        workload_class: input.workload_class,
        basis,
        evidence_class: evidenceClass,
        route_mode: routeMode,
        outcome,
        selection_source: selectionSource,
        manual_selection_wins: true,
        recommended: null,
        manual_selection: null,
        alternates: [],
        excluded,
        estimated_cost_micros: estimates.cost,
        estimated_tokens: estimates.tokens,
        estimate_evidence_class: input.estimate_evidence_class,
      },
    };
  }
  const pick = parsePick(input.recommended);
  if (pick === null) {
    return fail;
  }
  if (
    (basis === 'history_based' || basis === 'mixed') &&
    !(evidenceClass === 'developing' || evidenceClass === 'established')
  ) {
    return fail;
  }
  const expectedSource: LiveRecommendationSelectionSource =
    manual !== null ? 'manual_selection' : routeMode === 'pinned' ? 'pinned' : 'recommendation';
  if (selectionSource !== expectedSource) {
    return fail;
  }
  if (pick.reason !== expectedRecommendationReason(routeMode, basis)) {
    return fail;
  }
  if (
    pick.effort_rationale !== (pick.effort !== null ? 'configured_route_effort' : 'effort_unknown')
  ) {
    return fail;
  }
  const pickIdentity = identityTuple(pick);
  const alternateIdentities: string[][] = [];
  for (let index = 0; index < input.alternates.length; index += 1) {
    const alternate = parseAlternate(input.alternates[index], index + 2);
    if (alternate === null) {
      return fail;
    }
    const identity = identityTuple(alternate);
    if (
      sameIdentity(identity, pickIdentity) ||
      alternateIdentities.some((seen) => sameIdentity(seen, identity))
    ) {
      return fail;
    }
    alternateIdentities.push(identity);
    alternates.push(alternate);
  }
  let previous: string[] | null = null;
  for (const row of input.excluded) {
    const route = parseExcluded(row);
    if (route === null) {
      return fail;
    }
    const identity = identityTuple(route);
    if (
      (previous !== null && compareIdentity(previous, identity) >= 0) ||
      sameIdentity(identity, pickIdentity) ||
      alternateIdentities.some((seen) => sameIdentity(seen, identity))
    ) {
      return fail;
    }
    previous = identity;
    excluded.push(route);
  }
  return {
    ok: true,
    value: {
      contract_version: LIVE_RECOMMENDATION_CONTRACT_VERSION,
      recommendation_version: LIVE_RECOMMENDATION_RECOMMENDATION_VERSION,
      task_id: input.task_id,
      workload_class: input.workload_class,
      basis,
      evidence_class: evidenceClass,
      route_mode: routeMode,
      outcome,
      selection_source: selectionSource,
      manual_selection_wins: true,
      recommended: pick,
      manual_selection: manual,
      alternates,
      excluded,
      estimated_cost_micros: estimates.cost,
      estimated_tokens: estimates.tokens,
      estimate_evidence_class: input.estimate_evidence_class,
    },
  };
}

/**
 * Parses the `200` recommendation preview response (`{contract_version,
 * project_id, recommendation}`): exact wrapper keys, the current wrapper
 * `contract_version` 34, the project echo equal to the requested project and
 * the adaptive-routing-contract-3 record with its exact seventeen keys and
 * invariants, including the `task_id` echo equal to the requested task id.
 * Any drift fails closed as `interface_live_payload`.
 */
export function parseLiveRecommendationResponse(
  input: unknown,
  expectedProjectId: string,
  expectedTaskId: string,
): ParseResult<LiveRecommendationResponse> {
  const fail = { ok: false as const, label: LIVE_PAYLOAD_INVALID };
  if (!isLiveProjectToken(expectedProjectId) || !isLiveTaskToken(expectedTaskId)) {
    return fail;
  }
  if (!isRecord(input) || !exactKeys(input, LIVE_RECOMMENDATION_RESPONSE_KEYS)) {
    return fail;
  }
  if (input.contract_version !== LIVE_PRODUCT_API_CONTRACT_VERSION) {
    return fail;
  }
  if (typeof input.project_id !== 'string' || input.project_id !== expectedProjectId) {
    return fail;
  }
  const parsed = parseRecommendationRecord(input.recommendation, expectedTaskId);
  if (!parsed.ok) {
    return fail;
  }
  return {
    ok: true,
    value: {
      contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
      project_id: input.project_id,
      recommendation: parsed.value,
    },
  };
}

export type LiveRecommendationPreviewBody = Record<string, unknown>;

/**
 * Builds one bounded contract-version-32 preview request body from the
 * composer task id, the caller-supplied preview inputs and the optional manual
 * selection from the composer fields. The preview inputs are a JSON object
 * with required top-level keys `candidates`, `requirements` and
 * `strategy_enabled` and optional `workload_class` and `estimate`; unknown or
 * missing keys, a malformed JSON text, an over-bound candidate count or body
 * size, an invalid task id (the composer task-id bound `[A-Za-z0-9_-]` 1..=64
 * bytes, stricter than the route and record 128-character token) and an
 * incomplete or invalid manual selection are refused locally before any
 * request. The server stays authoritative for the per-candidate field rules.
 */
export function buildLiveRecommendationPreviewRequest(input: {
  taskId: string;
  previewInputsText: string;
  selection: LiveComposerSelection;
}): { ok: true; body: LiveRecommendationPreviewBody } | { ok: false; label: string } {
  if (!isLiveTaskToken(input.taskId)) {
    return { ok: false, label: LIVE_RECOMMENDATION_TASK_ID_INVALID };
  }
  let preview: unknown;
  try {
    preview = JSON.parse(input.previewInputsText);
  } catch {
    return { ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID };
  }
  if (!isRecord(preview)) {
    return { ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID };
  }
  const keys = Object.keys(preview);
  if (!keys.every((key) => (PREVIEW_INPUT_KEYS as readonly string[]).includes(key))) {
    return { ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID };
  }
  for (const required of ['candidates', 'requirements', 'strategy_enabled'] as const) {
    if (!Object.hasOwn(preview, required)) {
      return { ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID };
    }
  }
  if (
    !Array.isArray(preview.candidates) ||
    preview.candidates.length > LIVE_RECOMMENDATION_MAX_CANDIDATES
  ) {
    return { ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID };
  }
  if (!isRecord(preview.requirements) || typeof preview.strategy_enabled !== 'boolean') {
    return { ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID };
  }
  if (
    Object.hasOwn(preview, 'workload_class') &&
    preview.workload_class !== null &&
    !isTokenAtMost(preview.workload_class, 128)
  ) {
    return { ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID };
  }
  if (
    Object.hasOwn(preview, 'estimate') &&
    preview.estimate !== null &&
    !isRecord(preview.estimate)
  ) {
    return { ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID };
  }
  const provider = input.selection.provider.trim();
  const model = input.selection.model.trim();
  const effort = input.selection.effort;
  if (effort !== '' && !isEffortLabel(effort)) {
    return { ok: false, label: LIVE_RECOMMENDATION_SELECTION_INVALID };
  }
  let manual: Record<string, string> | null = null;
  if (provider !== '' || model !== '' || effort !== '') {
    if (!isTokenAtMost(provider, 64) || !isTokenAtMost(model, 128)) {
      return { ok: false, label: LIVE_RECOMMENDATION_SELECTION_INVALID };
    }
    manual = { provider, model };
    if (effort !== '') {
      manual.effort = effort;
    }
  }
  const body: LiveRecommendationPreviewBody = { task_id: input.taskId };
  if (Object.hasOwn(preview, 'workload_class')) {
    body.workload_class = preview.workload_class;
  }
  body.strategy_enabled = preview.strategy_enabled;
  body.candidates = preview.candidates;
  body.requirements = preview.requirements;
  if (Object.hasOwn(preview, 'estimate')) {
    body.estimate = preview.estimate;
  }
  if (manual !== null) {
    body.manual_selection = manual;
  }
  const bytes = new TextEncoder().encode(JSON.stringify(body)).length;
  if (bytes > LIVE_RECOMMENDATION_MAX_BODY_BYTES) {
    return { ok: false, label: LIVE_RECOMMENDATION_REQUEST_INVALID };
  }
  return { ok: true, body };
}

/**
 * Requests one project recommendation preview (`POST
 * /api/v1/projects/{project}/recommendation/preview`) with same-origin
 * credentials, `Accept`/`Content-Type: application/json` and the session
 * `X-CSRF-Token` header. Called only on an explicit preview action; performs
 * exactly one request, requires status `200` and never retries automatically.
 * The preview writes nothing and makes no provider call.
 */
export async function previewLiveRecommendation(input: {
  apiBase: string;
  projectId: string;
  taskId: string;
  body: LiveRecommendationPreviewBody;
  csrfToken: string;
  fetchImpl?: typeof fetch;
}): Promise<ParseResult<LiveRecommendationResponse>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  if (
    !isLiveProjectToken(input.projectId) ||
    !isLiveTaskToken(input.taskId) ||
    input.csrfToken.length === 0
  ) {
    return { ok: false, label: LIVE_PAYLOAD_INVALID };
  }
  const prefix = base.value === '' ? '' : base.value;
  let response: Response;
  let text: string;
  try {
    response = await (input.fetchImpl ?? fetch)(
      `${prefix}/api/v1/projects/${input.projectId}/recommendation/preview`,
      {
        method: 'POST',
        credentials: 'same-origin',
        cache: 'no-store',
        headers: {
          Accept: 'application/json',
          'Content-Type': 'application/json',
          'X-CSRF-Token': input.csrfToken,
        },
        body: JSON.stringify(input.body),
      },
    );
    text = await response.text();
  } catch {
    return { ok: false, label: 'network_error' };
  }
  let value: unknown;
  let parsedBody = true;
  try {
    value = JSON.parse(text);
  } catch {
    parsedBody = false;
    value = undefined;
  }
  if (response.status !== 200) {
    if (!parsedBody) {
      return { ok: false, label: LIVE_PAYLOAD_INVALID };
    }
    const mapped = parseLiveErrorResponse(response.status, value);
    if (!mapped.ok) {
      return mapped;
    }
    return {
      ok: false,
      label: mapped.value.kind === 'resync' ? LIVE_PAYLOAD_INVALID : mapped.value.error,
    };
  }
  if (!parsedBody) {
    return { ok: false, label: LIVE_PAYLOAD_INVALID };
  }
  return parseLiveRecommendationResponse(value, input.projectId, input.taskId);
}
