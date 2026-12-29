/**
 * WP08/WP12 Knowledge management read-only view model.
 *
 * The model reads only the strict, fail-closed read-model payload defined by
 * `docs/contracts/knowledge-view-contracts.md` (contract 1, Round 19 Q257) and
 * the WP08 project knowledge vocabulary. It never calls a WP08 storage API,
 * never writes a record or preference, never approves, promotes, ignores or
 * deletes anything and never reads hidden reasoning. A malformed read model
 * fails closed with a fixed reason label before any list renders.
 */

import type { ParseResult } from './events';

export const KNOWLEDGE_VIEW_CONTRACT_VERSION = 1;
export const KNOWLEDGE_PAYLOAD_INVALID = 'interface_knowledge_payload';

/** Fixed WP08 layer order (`KNOWLEDGE_LAYER_ORDER`). */
export const KNOWLEDGE_LAYER_ORDER = [
  'global_memory',
  'project_knowledge',
  'retained_task_state',
  'temporary_session_context',
  'agent_assignment_context',
  'retained_artifact',
] as const;
export type KnowledgeLayerId = (typeof KNOWLEDGE_LAYER_ORDER)[number];
export const KNOWLEDGE_LAYER_LABELS: Record<KnowledgeLayerId, string> = {
  global_memory: 'Global memory',
  project_knowledge: 'Project knowledge',
  retained_task_state: 'Retained task state',
  temporary_session_context: 'Temporary session context',
  agent_assignment_context: 'Agent assignment context',
  retained_artifact: 'Retained artifact',
};

/** Fixed WP08 flag order (`KNOWLEDGE_FLAG_ORDER`). */
export const KNOWLEDGE_FLAG_ORDER = [
  'duplicate',
  'conflict',
  'stale_fact',
  'weak_provenance',
  'broken_reference',
  'unresolved_contradiction',
] as const;
export type KnowledgeFlagId = (typeof KNOWLEDGE_FLAG_ORDER)[number];
export const KNOWLEDGE_FLAG_LABELS: Record<KnowledgeFlagId, string> = {
  duplicate: 'Duplicate',
  conflict: 'Conflict',
  stale_fact: 'Stale fact',
  weak_provenance: 'Weak provenance',
  broken_reference: 'Broken reference',
  unresolved_contradiction: 'Unresolved contradiction',
};
export const KNOWLEDGE_FLAG_ICONS: Record<KnowledgeFlagId, string> = {
  duplicate: 'ph-copy',
  conflict: 'ph-warning',
  stale_fact: 'ph-clock',
  weak_provenance: 'ph-question',
  broken_reference: 'ph-link-break',
  unresolved_contradiction: 'ph-warning-octagon',
};

export const KNOWLEDGE_ORIGIN_ORDER = ['explicit', 'inferred'] as const;
export type KnowledgeOriginId = (typeof KNOWLEDGE_ORIGIN_ORDER)[number];
export const KNOWLEDGE_ORIGIN_LABELS: Record<KnowledgeOriginId, string> = {
  explicit: 'Explicit',
  inferred: 'Inferred',
};

export const KNOWLEDGE_VERIFICATION_ORDER = [
  'unverified',
  'verified',
  'contradicted',
  'stale',
] as const;
export type KnowledgeVerificationId = (typeof KNOWLEDGE_VERIFICATION_ORDER)[number];
export const KNOWLEDGE_VERIFICATION_LABELS: Record<KnowledgeVerificationId, string> = {
  unverified: 'Unverified',
  verified: 'Verified',
  contradicted: 'Contradicted',
  stale: 'Stale',
};

export const KNOWLEDGE_SENSITIVITY_ORDER = [
  'public',
  'internal',
  'sensitive',
  'restricted',
] as const;
export type KnowledgeSensitivityId = (typeof KNOWLEDGE_SENSITIVITY_ORDER)[number];
export const KNOWLEDGE_SENSITIVITY_LABELS: Record<KnowledgeSensitivityId, string> = {
  public: 'Public',
  internal: 'Internal',
  sensitive: 'Sensitive',
  restricted: 'Restricted',
};

export const KNOWLEDGE_RETENTION_ORDER = ['session', 'task', 'project', 'persistent'] as const;
export type KnowledgeRetentionId = (typeof KNOWLEDGE_RETENTION_ORDER)[number];
export const KNOWLEDGE_RETENTION_LABELS: Record<KnowledgeRetentionId, string> = {
  session: 'Session',
  task: 'Task',
  project: 'Project',
  persistent: 'Persistent',
};

export const KNOWLEDGE_MEMORY_KIND_ORDER = [
  'preference',
  'temporary_instruction',
  'convention',
  'procedure',
  'fact',
  'experience',
] as const;
export type KnowledgeMemoryKindId = (typeof KNOWLEDGE_MEMORY_KIND_ORDER)[number];
export const KNOWLEDGE_MEMORY_KIND_LABELS: Record<KnowledgeMemoryKindId, string> = {
  preference: 'Preference',
  temporary_instruction: 'Temporary instruction',
  convention: 'Convention',
  procedure: 'Procedure',
  fact: 'Fact',
  experience: 'Experience',
};

/** Fixed WP08 exclusion reason order (`ExclusionReason`). */
export const KNOWLEDGE_EXCLUSION_REASON_ORDER = [
  'generated',
  'dependency',
  'cache',
  'sensitive',
  'explicit',
] as const;
export type KnowledgeExclusionReasonId = (typeof KNOWLEDGE_EXCLUSION_REASON_ORDER)[number];
export const KNOWLEDGE_EXCLUSION_REASON_LABELS: Record<KnowledgeExclusionReasonId, string> = {
  generated: 'Generated',
  dependency: 'Dependency',
  cache: 'Cache',
  sensitive: 'Sensitive',
  explicit: 'Explicit',
};

export const KNOWLEDGE_FRESHNESS_ORDER = ['fresh', 'stale', 'index_missing'] as const;
export type KnowledgeFreshnessId = (typeof KNOWLEDGE_FRESHNESS_ORDER)[number];
export const KNOWLEDGE_FRESHNESS_LABELS: Record<KnowledgeFreshnessId, string> = {
  fresh: 'Fresh',
  stale: 'Stale',
  index_missing: 'Index missing',
};

/** Fixed Round 6 Q86 preference choices (`PREFERENCE_ACTION_ORDER`); Ignore is the default. */
export const PREFERENCE_ACTION_ORDER = ['save_globally', 'save_for_project', 'ignore'] as const;
export type PreferenceActionId = (typeof PREFERENCE_ACTION_ORDER)[number];
export const PREFERENCE_ACTION_LABELS: Record<PreferenceActionId, string> = {
  save_globally: 'Save globally',
  save_for_project: 'Save for this project',
  ignore: 'Ignore',
};
export const PREFERENCE_DEFAULT_ACTION: PreferenceActionId = 'ignore';

export const PREFERENCE_STATUS_ORDER = [
  'ignored',
  'saved_for_project',
  'pending_global_promotion',
  'saved_globally',
  'declined',
] as const;
export type PreferenceStatusId = (typeof PREFERENCE_STATUS_ORDER)[number];
export const PREFERENCE_STATUS_LABELS: Record<PreferenceStatusId, string> = {
  ignored: 'Ignored',
  saved_for_project: 'Saved for this project',
  pending_global_promotion: 'Pending global promotion',
  saved_globally: 'Saved globally',
  declined: 'Declined',
};

export const KNOWLEDGE_TOKEN_MAX_CHARS = 128;
export const KNOWLEDGE_TITLE_MAX_CHARS = 128;
export const KNOWLEDGE_TEXT_MAX_CHARS = 8_192;
export const KNOWLEDGE_MAX_SOURCES = 16;
export const KNOWLEDGE_SOURCE_PATH_MAX_CHARS = 256;
export const KNOWLEDGE_EXCLUSION_PATH_MAX_CHARS = 256;
export const KNOWLEDGE_MAX_REPETITIONS = 1_000;
export const KNOWLEDGE_MAX_SCOPES = 64;
export const KNOWLEDGE_MAX_ENTRIES = 64;
export const KNOWLEDGE_MAX_PREFERENCES = 64;
export const KNOWLEDGE_MAX_EXCLUSIONS = 512;
export const KNOWLEDGE_COUNT_MAX = 1_000_000_000;
export const KNOWLEDGE_REVISION_MAX = 1_000_000;
/** JavaScript Date displayable range in unix seconds (checked_at, updated_at). */
export const KNOWLEDGE_UNIX_SECONDS_MAX = 8_640_000_000_000;

export interface KnowledgeSource {
  path: string;
  revision: string;
}

export interface KnowledgeEntry {
  knowledge_id: string;
  layer: KnowledgeLayerId;
  scope_id: string;
  origin: KnowledgeOriginId;
  memory_kind: KnowledgeMemoryKindId;
  title: string;
  verification: KnowledgeVerificationId;
  confidence_percent: number;
  sensitivity: KnowledgeSensitivityId;
  retention: KnowledgeRetentionId;
  revision: number;
  sources: KnowledgeSource[];
  flags: KnowledgeFlagId[];
  quarantined: boolean;
  user_authored: boolean;
}

export interface KnowledgeScopeRow {
  branch: string;
  worktree: string;
  revision: string;
  updated_at: number;
  entry_count: number;
  file_count: number;
  symbol_count: number;
  exclusion_count: number;
}

export interface KnowledgeFreshness {
  status: KnowledgeFreshnessId;
  checked_at: number;
}

export interface KnowledgePreference {
  preference_id: string;
  origin: KnowledgeOriginId;
  explicit: boolean;
  text: string;
  repetitions: number;
  status: PreferenceStatusId;
}

export interface KnowledgeExclusion {
  path: string;
  reason: KnowledgeExclusionReasonId;
}

export interface KnowledgeReadModel {
  schema_version: 1;
  project_id: string;
  freshness: KnowledgeFreshness;
  active_scope: { branch: string; worktree: string } | null;
  scopes: KnowledgeScopeRow[];
  entries: KnowledgeEntry[];
  preferences: KnowledgePreference[];
  exclusions: KnowledgeExclusion[];
}

const TOKEN_PATTERN = /^[A-Za-z0-9_.:-]+$/;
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

function isUnixSeconds(value: unknown): value is number {
  return isNonNegativeInt(value) && value <= KNOWLEDGE_UNIX_SECONDS_MAX;
}

function isToken(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= KNOWLEDGE_TOKEN_MAX_CHARS &&
    TOKEN_PATTERN.test(value)
  );
}

function isReference(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= KNOWLEDGE_TOKEN_MAX_CHARS &&
    REFERENCE_PATTERN.test(value)
  );
}

/** Rejects every Unicode control character (Cc: U+0000-U+001F, U+007F-U+009F). */
function hasControlChars(value: string, allowWhitespace: boolean): boolean {
  for (const char of value) {
    const code = char.codePointAt(0) ?? 0;
    if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) {
      if (allowWhitespace && (code === 0x09 || code === 0x0a)) {
        continue;
      }
      return true;
    }
  }
  return false;
}

function isTitle(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.trim().length >= 1 &&
    charCount(value) <= KNOWLEDGE_TITLE_MAX_CHARS &&
    !hasControlChars(value, false)
  );
}

function isText(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.trim().length >= 1 &&
    charCount(value) <= KNOWLEDGE_TEXT_MAX_CHARS &&
    !hasControlChars(value, true)
  );
}

/** Mirrors WP08 `validate_source_path`: relative, no `.`/`..` segment, no leading `/`. */
function isSourcePath(value: unknown): value is string {
  if (typeof value !== 'string' || value.length < 1) {
    return false;
  }
  if (charCount(value) > KNOWLEDGE_SOURCE_PATH_MAX_CHARS || hasControlChars(value, false)) {
    return false;
  }
  if (value.startsWith('/')) {
    return false;
  }
  return value.split('/').every((segment) => segment !== '..' && segment !== '.');
}

/** Mirrors WP08 `validate_exclusion_prefix`: one trailing `/` stripped, no `.`/`..`, no backslash. */
function isExclusionPath(value: unknown): value is string {
  if (typeof value !== 'string' || value.length < 1) {
    return false;
  }
  const trimmed = value.endsWith('/') ? value.slice(0, -1) : value;
  if (trimmed.length < 1) {
    return false;
  }
  if (charCount(trimmed) > KNOWLEDGE_EXCLUSION_PATH_MAX_CHARS || hasControlChars(trimmed, false)) {
    return false;
  }
  if (trimmed.startsWith('/') || trimmed.includes('\\')) {
    return false;
  }
  return trimmed.split('/').every((segment) => segment !== '..' && segment !== '.');
}

function isLabelList(value: unknown, list: readonly string[]): boolean {
  return typeof value === 'string' && list.includes(value);
}

const TOP_LEVEL_KEYS = [
  'schema_version',
  'project_id',
  'freshness',
  'active_scope',
  'scopes',
  'entries',
  'preferences',
  'exclusions',
] as const;
const FRESHNESS_KEYS = ['status', 'checked_at'] as const;
const SCOPE_REF_KEYS = ['branch', 'worktree'] as const;
const SCOPE_KEYS = [
  'branch',
  'worktree',
  'revision',
  'updated_at',
  'entry_count',
  'file_count',
  'symbol_count',
  'exclusion_count',
] as const;
const ENTRY_KEYS = [
  'knowledge_id',
  'layer',
  'scope_id',
  'origin',
  'memory_kind',
  'title',
  'verification',
  'confidence_percent',
  'sensitivity',
  'retention',
  'revision',
  'sources',
  'flags',
  'quarantined',
  'user_authored',
] as const;
const SOURCE_KEYS = ['path', 'revision'] as const;
const PREFERENCE_KEYS = [
  'preference_id',
  'origin',
  'explicit',
  'text',
  'repetitions',
  'status',
] as const;
const EXCLUSION_KEYS = ['path', 'reason'] as const;

function parseScopeReference(input: unknown): { branch: string; worktree: string } | null {
  if (!isRecord(input) || !exactKeys(input, SCOPE_REF_KEYS)) {
    return null;
  }
  if (!isReference(input.branch) || !isReference(input.worktree)) {
    return null;
  }
  return { branch: input.branch, worktree: input.worktree };
}

function parseScopes(input: unknown): KnowledgeScopeRow[] | null {
  if (!Array.isArray(input) || input.length > KNOWLEDGE_MAX_SCOPES) {
    return null;
  }
  const rows: KnowledgeScopeRow[] = [];
  for (const raw of input) {
    if (!isRecord(raw) || !exactKeys(raw, SCOPE_KEYS)) {
      return null;
    }
    if (
      !isReference(raw.branch) ||
      !isReference(raw.worktree) ||
      !isReference(raw.revision) ||
      !isUnixSeconds(raw.updated_at) ||
      !isNonNegativeInt(raw.entry_count) ||
      !isNonNegativeInt(raw.file_count) ||
      !isNonNegativeInt(raw.symbol_count) ||
      !isNonNegativeInt(raw.exclusion_count)
    ) {
      return null;
    }
    if (
      raw.entry_count > KNOWLEDGE_COUNT_MAX ||
      raw.file_count > KNOWLEDGE_COUNT_MAX ||
      raw.symbol_count > KNOWLEDGE_COUNT_MAX ||
      raw.exclusion_count > KNOWLEDGE_COUNT_MAX ||
      raw.file_count > raw.entry_count ||
      raw.symbol_count > raw.entry_count
    ) {
      return null;
    }
    const previous = rows.at(-1);
    if (previous) {
      const left = `${previous.branch}\u0000${previous.worktree}`;
      const right = `${raw.branch}\u0000${raw.worktree}`;
      if (left >= right) {
        return null;
      }
    }
    rows.push({
      branch: raw.branch,
      worktree: raw.worktree,
      revision: raw.revision,
      updated_at: raw.updated_at,
      entry_count: raw.entry_count,
      file_count: raw.file_count,
      symbol_count: raw.symbol_count,
      exclusion_count: raw.exclusion_count,
    });
  }
  return rows;
}

function parseSources(input: unknown): KnowledgeSource[] | null {
  if (!Array.isArray(input) || input.length > KNOWLEDGE_MAX_SOURCES) {
    return null;
  }
  const sources: KnowledgeSource[] = [];
  for (const raw of input) {
    if (!isRecord(raw) || !exactKeys(raw, SOURCE_KEYS)) {
      return null;
    }
    if (!isSourcePath(raw.path) || !isToken(raw.revision)) {
      return null;
    }
    sources.push({ path: raw.path, revision: raw.revision });
  }
  return sources;
}

function parseFlags(input: unknown): KnowledgeFlagId[] | null {
  if (!Array.isArray(input) || input.length > KNOWLEDGE_FLAG_ORDER.length) {
    return null;
  }
  const flags: KnowledgeFlagId[] = [];
  let previousIndex = -1;
  for (const raw of input) {
    if (!isLabelList(raw, KNOWLEDGE_FLAG_ORDER)) {
      return null;
    }
    const index = KNOWLEDGE_FLAG_ORDER.indexOf(raw as KnowledgeFlagId);
    if (index <= previousIndex) {
      return null;
    }
    previousIndex = index;
    flags.push(raw as KnowledgeFlagId);
  }
  return flags;
}

function parseEntries(input: unknown): KnowledgeEntry[] | null {
  if (!Array.isArray(input) || input.length > KNOWLEDGE_MAX_ENTRIES) {
    return null;
  }
  const entries: KnowledgeEntry[] = [];
  for (const raw of input) {
    if (!isRecord(raw) || !exactKeys(raw, ENTRY_KEYS)) {
      return null;
    }
    if (
      !isToken(raw.knowledge_id) ||
      !isLabelList(raw.layer, KNOWLEDGE_LAYER_ORDER) ||
      !isToken(raw.scope_id) ||
      !isLabelList(raw.origin, KNOWLEDGE_ORIGIN_ORDER) ||
      !isLabelList(raw.memory_kind, KNOWLEDGE_MEMORY_KIND_ORDER) ||
      !isTitle(raw.title) ||
      !isLabelList(raw.verification, KNOWLEDGE_VERIFICATION_ORDER) ||
      !isNonNegativeInt(raw.confidence_percent) ||
      !isLabelList(raw.sensitivity, KNOWLEDGE_SENSITIVITY_ORDER) ||
      !isLabelList(raw.retention, KNOWLEDGE_RETENTION_ORDER) ||
      !isNonNegativeInt(raw.revision) ||
      typeof raw.quarantined !== 'boolean' ||
      typeof raw.user_authored !== 'boolean'
    ) {
      return null;
    }
    if (raw.confidence_percent > 100 || raw.revision < 1 || raw.revision > KNOWLEDGE_REVISION_MAX) {
      return null;
    }
    const sources = parseSources(raw.sources);
    if (sources === null) {
      return null;
    }
    const flags = parseFlags(raw.flags);
    if (flags === null) {
      return null;
    }
    const layer = raw.layer as KnowledgeLayerId;
    const memoryKind = raw.memory_kind as KnowledgeMemoryKindId;
    const verification = raw.verification as KnowledgeVerificationId;
    const retention = raw.retention as KnowledgeRetentionId;
    // Quarantine mirrors `is_quarantined_for_scope` in a project-scoped read
    // model: only misplaced global-memory rows are quarantined.
    if ((layer === 'global_memory') !== raw.quarantined) {
      return null;
    }
    if (layer !== 'global_memory' && raw.scope_id === 'global') {
      return null;
    }
    if (
      memoryKind === 'temporary_instruction' &&
      (layer !== 'temporary_session_context' || retention !== 'session')
    ) {
      return null;
    }
    if (flags.includes('stale_fact') !== (verification === 'stale')) {
      return null;
    }
    if (flags.includes('unresolved_contradiction') !== (verification === 'contradicted')) {
      return null;
    }
    const previous = entries.at(-1);
    if (previous && previous.knowledge_id >= raw.knowledge_id) {
      return null;
    }
    entries.push({
      knowledge_id: raw.knowledge_id,
      layer,
      scope_id: raw.scope_id,
      origin: raw.origin as KnowledgeOriginId,
      memory_kind: memoryKind,
      title: raw.title,
      verification,
      confidence_percent: raw.confidence_percent,
      sensitivity: raw.sensitivity as KnowledgeSensitivityId,
      retention,
      revision: raw.revision,
      sources,
      flags,
      quarantined: raw.quarantined,
      user_authored: raw.user_authored,
    });
  }
  return entries;
}

function parsePreferences(input: unknown): KnowledgePreference[] | null {
  if (!Array.isArray(input) || input.length > KNOWLEDGE_MAX_PREFERENCES) {
    return null;
  }
  const preferences: KnowledgePreference[] = [];
  for (const raw of input) {
    if (!isRecord(raw) || !exactKeys(raw, PREFERENCE_KEYS)) {
      return null;
    }
    if (
      !isToken(raw.preference_id) ||
      !isLabelList(raw.origin, KNOWLEDGE_ORIGIN_ORDER) ||
      typeof raw.explicit !== 'boolean' ||
      !isText(raw.text) ||
      !isNonNegativeInt(raw.repetitions) ||
      !isLabelList(raw.status, PREFERENCE_STATUS_ORDER)
    ) {
      return null;
    }
    if (raw.repetitions < 1 || raw.repetitions > KNOWLEDGE_MAX_REPETITIONS) {
      return null;
    }
    const previous = preferences.at(-1);
    if (previous && previous.preference_id >= raw.preference_id) {
      return null;
    }
    preferences.push({
      preference_id: raw.preference_id,
      origin: raw.origin as KnowledgeOriginId,
      explicit: raw.explicit,
      text: raw.text,
      repetitions: raw.repetitions,
      status: raw.status as PreferenceStatusId,
    });
  }
  return preferences;
}

function parseExclusions(input: unknown): KnowledgeExclusion[] | null {
  if (!Array.isArray(input) || input.length > KNOWLEDGE_MAX_EXCLUSIONS) {
    return null;
  }
  const exclusions: KnowledgeExclusion[] = [];
  for (const raw of input) {
    if (!isRecord(raw) || !exactKeys(raw, EXCLUSION_KEYS)) {
      return null;
    }
    if (!isExclusionPath(raw.path) || !isLabelList(raw.reason, KNOWLEDGE_EXCLUSION_REASON_ORDER)) {
      return null;
    }
    const previous = exclusions.at(-1);
    if (previous && previous.path >= raw.path) {
      return null;
    }
    exclusions.push({
      path: raw.path,
      reason: raw.reason as KnowledgeExclusionReasonId,
    });
  }
  return exclusions;
}

/**
 * Strict fail-closed validation of the WP08/WP12 knowledge read model. Any
 * missing or extra key, out-of-range value, duplicate or out-of-order row and
 * unknown label fails with `interface_knowledge_payload` before any render.
 */
export function parseKnowledgeReadModel(input: unknown): ParseResult<KnowledgeReadModel> {
  const fail = { ok: false as const, label: KNOWLEDGE_PAYLOAD_INVALID };
  if (!isRecord(input) || !exactKeys(input, TOP_LEVEL_KEYS)) {
    return fail;
  }
  if (input.schema_version !== KNOWLEDGE_VIEW_CONTRACT_VERSION) {
    return fail;
  }
  if (!isToken(input.project_id) || input.project_id === 'global') {
    return fail;
  }
  if (!isRecord(input.freshness) || !exactKeys(input.freshness, FRESHNESS_KEYS)) {
    return fail;
  }
  if (
    !isLabelList(input.freshness.status, KNOWLEDGE_FRESHNESS_ORDER) ||
    !isUnixSeconds(input.freshness.checked_at)
  ) {
    return fail;
  }
  const freshness: KnowledgeFreshness = {
    status: input.freshness.status as KnowledgeFreshnessId,
    checked_at: input.freshness.checked_at,
  };
  let activeScope: { branch: string; worktree: string } | null = null;
  if (input.active_scope !== null) {
    activeScope = parseScopeReference(input.active_scope);
    if (activeScope === null) {
      return fail;
    }
  }
  const scopes = parseScopes(input.scopes);
  if (scopes === null) {
    return fail;
  }
  const entries = parseEntries(input.entries);
  if (entries === null) {
    return fail;
  }
  const preferences = parsePreferences(input.preferences);
  if (preferences === null) {
    return fail;
  }
  const exclusions = parseExclusions(input.exclusions);
  if (exclusions === null) {
    return fail;
  }
  if (freshness.status === 'index_missing') {
    if (activeScope !== null || scopes.length > 0 || exclusions.length > 0) {
      return fail;
    }
  } else {
    if (activeScope === null || scopes.length === 0) {
      return fail;
    }
    const active = activeScope;
    if (
      !scopes.some((scope) => scope.branch === active.branch && scope.worktree === active.worktree)
    ) {
      return fail;
    }
  }
  return {
    ok: true,
    value: {
      schema_version: KNOWLEDGE_VIEW_CONTRACT_VERSION,
      project_id: input.project_id,
      freshness,
      active_scope: activeScope,
      scopes,
      entries,
      preferences,
      exclusions,
    },
  };
}

export interface KnowledgeFlagLabel {
  flag: KnowledgeFlagId;
  label: string;
  icon: string;
}

export interface KnowledgeEntryRow {
  id: string;
  title: string;
  layer: KnowledgeLayerId;
  layerLabel: string;
  kindLabel: string;
  originLabel: string;
  verificationLabel: string;
  sensitivityLabel: string;
  retentionLabel: string;
  confidencePercent: number;
  revision: number;
  flags: KnowledgeFlagLabel[];
  quarantined: boolean;
  sourceCount: number;
  userAuthored: boolean;
  deletionText: string;
}

export interface KnowledgeLayerGroup {
  layer: KnowledgeLayerId;
  label: string;
  entries: KnowledgeEntryRow[];
}

export interface KnowledgeScopeRowView {
  branch: string;
  worktree: string;
  revision: string;
  countsText: string;
}

export interface KnowledgePreferenceChoice {
  action: PreferenceActionId;
  label: string;
  isDefault: boolean;
}

export interface KnowledgePreferenceRow {
  id: string;
  text: string;
  originLabel: string;
  repetitions: number;
  origin: KnowledgeOriginId;
  explicit: boolean;
  choices: KnowledgePreferenceChoice[];
}

export interface KnowledgeExclusionRow {
  path: string;
  reasonLabel: string;
}

export interface KnowledgeView {
  freshnessStatus: KnowledgeFreshnessId;
  freshnessLabel: string;
  checkedAt: number;
  activeScopeText: string;
  scopeRows: KnowledgeScopeRowView[];
  layers: KnowledgeLayerGroup[];
  entryCount: number;
  quarantinedCount: number;
  pendingPreferences: KnowledgePreferenceRow[];
  preferenceCount: number;
  exclusions: KnowledgeExclusionRow[];
  exclusionCount: number;
}

export const PREFERENCE_CHOICES: readonly KnowledgePreferenceChoice[] = PREFERENCE_ACTION_ORDER.map(
  (action) => ({
    action,
    label: PREFERENCE_ACTION_LABELS[action],
    isDefault: action === PREFERENCE_DEFAULT_ACTION,
  }),
);

/**
 * WP08 `delete_knowledge_record` requires `authorized = true` only for
 * user-authored records. The read-only view only shows that boundary; it
 * never renders a delete control.
 */
export function knowledgeDeletionText(userAuthored: boolean): string {
  return userAuthored
    ? 'Deletion requires explicit owner authorization'
    : 'Derived entry · deletion does not require explicit owner authorization';
}

export function buildKnowledgeView(model: KnowledgeReadModel): KnowledgeView {
  const entryRows: KnowledgeEntryRow[] = model.entries.map((entry) => ({
    id: entry.knowledge_id,
    title: entry.title,
    layer: entry.layer,
    layerLabel: KNOWLEDGE_LAYER_LABELS[entry.layer],
    kindLabel: KNOWLEDGE_MEMORY_KIND_LABELS[entry.memory_kind],
    originLabel: KNOWLEDGE_ORIGIN_LABELS[entry.origin],
    verificationLabel: KNOWLEDGE_VERIFICATION_LABELS[entry.verification],
    sensitivityLabel: KNOWLEDGE_SENSITIVITY_LABELS[entry.sensitivity],
    retentionLabel: KNOWLEDGE_RETENTION_LABELS[entry.retention],
    confidencePercent: entry.confidence_percent,
    revision: entry.revision,
    flags: entry.flags.map((flag) => ({
      flag,
      label: KNOWLEDGE_FLAG_LABELS[flag],
      icon: KNOWLEDGE_FLAG_ICONS[flag],
    })),
    quarantined: entry.quarantined,
    sourceCount: entry.sources.length,
    userAuthored: entry.user_authored,
    deletionText: knowledgeDeletionText(entry.user_authored),
  }));
  const layers: KnowledgeLayerGroup[] = KNOWLEDGE_LAYER_ORDER.map((layer) => ({
    layer,
    label: KNOWLEDGE_LAYER_LABELS[layer],
    entries: entryRows.filter((row) => row.layer === layer),
  }));
  const pendingPreferences: KnowledgePreferenceRow[] = model.preferences
    .filter((preference) => preference.status === 'pending_global_promotion')
    .map((preference) => ({
      id: preference.preference_id,
      text: preference.text,
      originLabel: KNOWLEDGE_ORIGIN_LABELS[preference.origin],
      repetitions: preference.repetitions,
      origin: preference.origin,
      explicit: preference.explicit,
      choices: PREFERENCE_CHOICES.map((choice) => ({ ...choice })),
    }));
  return {
    freshnessStatus: model.freshness.status,
    freshnessLabel: KNOWLEDGE_FRESHNESS_LABELS[model.freshness.status],
    checkedAt: model.freshness.checked_at,
    activeScopeText: model.active_scope
      ? `${model.active_scope.branch} · ${model.active_scope.worktree}`
      : 'No indexed scope',
    scopeRows: model.scopes.map((scope) => ({
      branch: scope.branch,
      worktree: scope.worktree,
      revision: scope.revision,
      countsText: `entries ${scope.entry_count} · files ${scope.file_count} · symbols ${scope.symbol_count} · exclusions ${scope.exclusion_count}`,
    })),
    layers,
    entryCount: entryRows.length,
    quarantinedCount: entryRows.filter((row) => row.quarantined).length,
    pendingPreferences,
    preferenceCount: model.preferences.length,
    exclusions: model.exclusions.map((exclusion) => ({
      path: exclusion.path,
      reasonLabel: KNOWLEDGE_EXCLUSION_REASON_LABELS[exclusion.reason],
    })),
    exclusionCount: model.exclusions.length,
  };
}
