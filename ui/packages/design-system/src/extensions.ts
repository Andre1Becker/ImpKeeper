/**
 * WP09/WP12 extension registry and provenance read-only view model.
 *
 * The model reads only the strict, fail-closed read-model payload defined by
 * `docs/contracts/extension-view-contracts.md` (contract 1, ADR 0138) and the
 * WP09 extension vocabulary. It never calls a WP09 registry API, never installs,
 * activates, deactivates, revokes, edits, deletes, loads or runs anything, never
 * carries instruction bodies, scripts, file content, credential values or tool
 * output text and never reads hidden reasoning. A malformed read model fails
 * closed with a fixed reason label before any state or list renders.
 */

import type { ParseResult } from './events';

export const EXTENSION_VIEW_CONTRACT_VERSION = 1;
export const EXTENSION_PAYLOAD_INVALID = 'interface_extension_payload';

/** Fixed WP09 extension-type order (`manifest.rs` `EXTENSION_TYPE_ORDER`, 15 types). */
export const EXTENSION_TYPE_ORDER = [
  'skill',
  'tool',
  'plugin',
  'mcp_server',
  'hook',
  'agent_template',
  'workflow_template',
  'provider_adapter',
  'context_processor',
  'output_filter',
  'knowledge_connector',
  'notification_connector',
  'evaluator',
  'ui_extension',
  'theme',
] as const;
export type ExtensionTypeId = (typeof EXTENSION_TYPE_ORDER)[number];
export const EXTENSION_TYPE_LABELS: Record<ExtensionTypeId, string> = {
  skill: 'Skill',
  tool: 'Tool',
  plugin: 'Plugin',
  mcp_server: 'MCP server',
  hook: 'Hook',
  agent_template: 'Agent template',
  workflow_template: 'Workflow template',
  provider_adapter: 'Provider adapter',
  context_processor: 'Context processor',
  output_filter: 'Output filter',
  knowledge_connector: 'Knowledge connector',
  notification_connector: 'Notification connector',
  evaluator: 'Evaluator',
  ui_extension: 'UI extension',
  theme: 'Theme',
};

/** Fixed WP09 manifest-origin order (`manifest.rs` `ORIGIN_KIND_ORDER`). */
export const ORIGIN_KIND_ORDER = [
  'local_directory',
  'archive',
  'project_package',
  'manual',
] as const;
export type OriginKindId = (typeof ORIGIN_KIND_ORDER)[number];
export const ORIGIN_KIND_LABELS: Record<OriginKindId, string> = {
  local_directory: 'Local directory',
  archive: 'Archive',
  project_package: 'Project package',
  manual: 'Manual',
};

/** Fixed WP09 permission-kind order (`manifest.rs` `PERMISSION_KIND_ORDER`). */
export const PERMISSION_KIND_ORDER = [
  'file_read',
  'file_write',
  'network',
  'credential',
  'shell',
  'process',
  'mcp',
  'browser',
  'env',
] as const;
export type PermissionKindId = (typeof PERMISSION_KIND_ORDER)[number];
export const PERMISSION_KIND_LABELS: Record<PermissionKindId, string> = {
  file_read: 'File read',
  file_write: 'File write',
  network: 'Network',
  credential: 'Credential',
  shell: 'Shell',
  process: 'Process',
  mcp: 'MCP',
  browser: 'Browser',
  env: 'Environment',
};

/** Fixed WP09 install-state order (`catalog.rs` `InstallState`). */
export const INSTALL_STATE_ORDER = ['installed_disabled', 'disabled'] as const;
export type ExtensionInstallStateId = (typeof INSTALL_STATE_ORDER)[number];
/** WP09 writes only `installed_disabled`; `disabled` stays reserved and is refused. */
export const RECORDED_INSTALL_STATE: ExtensionInstallStateId = 'installed_disabled';
export const INSTALL_STATE_LABELS: Record<ExtensionInstallStateId, string> = {
  installed_disabled: 'Installed (disabled)',
  disabled: 'Disabled',
};
export const INSTALL_STATE_ICONS: Record<ExtensionInstallStateId, string> = {
  installed_disabled: 'ph-package',
  disabled: 'ph-package',
};

/** Fixed WP09 install-scope order (`catalog.rs` `InstallScope`). */
export const INSTALL_SCOPE_ORDER = ['global', 'project'] as const;
export type ExtensionInstallScopeId = (typeof INSTALL_SCOPE_ORDER)[number];
export const INSTALL_SCOPE_LABELS: Record<ExtensionInstallScopeId, string> = {
  global: 'Global',
  project: 'Project',
};

/** Fixed WP09 scope-kind order, broadest to narrowest (`scope.rs` `SCOPE_KIND_ORDER`). */
export const SCOPE_KIND_ORDER = [
  'global',
  'project',
  'agent',
  'workflow',
  'task',
  'session',
  'request',
] as const;
export type ScopeKindId = (typeof SCOPE_KIND_ORDER)[number];
export const SCOPE_KIND_LABELS: Record<ScopeKindId, string> = {
  global: 'Global',
  project: 'Project',
  agent: 'Agent',
  workflow: 'Workflow',
  task: 'Task',
  session: 'Session',
  request: 'Request',
};

/** Fixed WP09 activation-state order (`scope.rs` `ACTIVATION_STATE_ORDER`). */
export const ACTIVATION_STATE_ORDER = ['active', 'deactivated', 'revoked'] as const;
export type ActivationStateId = (typeof ACTIVATION_STATE_ORDER)[number];
export const ACTIVATION_STATE_LABELS: Record<ActivationStateId, string> = {
  active: 'Active',
  deactivated: 'Deactivated',
  revoked: 'Revoked',
};
export const ACTIVATION_STATE_ICONS: Record<ActivationStateId, string> = {
  active: 'ph-check-circle',
  deactivated: 'ph-pause',
  revoked: 'ph-prohibit',
};

/**
 * UI-defined activation summary precedence over the recorded scopes:
 * `revoked` (any revoked row) > `active` (any active row) > `deactivated`
 * (any deactivated row) > `none` (no recorded scope row).
 */
export const ACTIVATION_SUMMARY_IDS = ['revoked', 'active', 'deactivated', 'none'] as const;
export type ActivationSummaryId = (typeof ACTIVATION_SUMMARY_IDS)[number];
export const ACTIVATION_SUMMARY_LABELS: Record<ActivationSummaryId, string> = {
  revoked: 'Revoked',
  active: 'Active',
  deactivated: 'Deactivated',
  none: 'No activation',
};
export const ACTIVATION_SUMMARY_ICONS: Record<ActivationSummaryId, string> = {
  revoked: 'ph-prohibit',
  active: 'ph-check-circle',
  deactivated: 'ph-pause',
  none: 'ph-minus',
};

/**
 * UI-defined fixture vocabulary for permission review. WP09 records review
 * rows and compares permission digests; it has no review-state enum.
 */
export const PERMISSION_REVIEW_ORDER = ['unreviewed', 'reviewed'] as const;
export type PermissionReviewId = (typeof PERMISSION_REVIEW_ORDER)[number];
export const PERMISSION_REVIEW_LABELS: Record<PermissionReviewId, string> = {
  unreviewed: 'Unreviewed',
  reviewed: 'Reviewed',
};
export const PERMISSION_REVIEW_ICONS: Record<PermissionReviewId, string> = {
  unreviewed: 'ph-question',
  reviewed: 'ph-check-circle',
};

/** Fixed WP09 trust-class order (`provenance.rs` `TRUST_CLASS_ORDER`, 7 classes). */
export const TRUST_CLASS_ORDER = [
  'built_in',
  'verified',
  'trusted_publisher',
  'community',
  'local',
  'modified',
  'quarantined',
] as const;
export type TrustClassId = (typeof TRUST_CLASS_ORDER)[number];
export const TRUST_CLASS_LABELS: Record<TrustClassId, string> = {
  built_in: 'Built-in',
  verified: 'Verified',
  trusted_publisher: 'Trusted publisher',
  community: 'Community',
  local: 'Local',
  modified: 'Modified',
  quarantined: 'Quarantined',
};
export const TRUST_CLASS_ICONS: Record<TrustClassId, string> = {
  built_in: 'ph-cube',
  verified: 'ph-seal-check',
  trusted_publisher: 'ph-buildings',
  community: 'ph-users',
  local: 'ph-folder',
  modified: 'ph-pencil-simple-line',
  quarantined: 'ph-prohibit',
};

/** Fixed WP09 compatibility-label order (`provenance.rs` `COMPATIBILITY_LABEL_ORDER`). */
export const COMPATIBILITY_LABEL_ORDER = [
  'fully_compatible',
  'adapted',
  'partially_compatible',
  'requires_configuration',
  'unsupported',
  'blocked',
] as const;
export type CompatibilityLabelId = (typeof COMPATIBILITY_LABEL_ORDER)[number];
export const COMPATIBILITY_LABEL_LABELS: Record<CompatibilityLabelId, string> = {
  fully_compatible: 'Fully compatible',
  adapted: 'Adapted',
  partially_compatible: 'Partially compatible',
  requires_configuration: 'Requires configuration',
  unsupported: 'Unsupported',
  blocked: 'Blocked',
};
export const COMPATIBILITY_LABEL_ICONS: Record<CompatibilityLabelId, string> = {
  fully_compatible: 'ph-check-circle',
  adapted: 'ph-pencil-simple-line',
  partially_compatible: 'ph-warning-circle',
  requires_configuration: 'ph-sliders',
  unsupported: 'ph-x-circle',
  blocked: 'ph-prohibit',
};

/** Fixed WP09 provenance-source-kind order (`provenance.rs`). */
export const PROVENANCE_SOURCE_KIND_ORDER = [
  'local_directory',
  'archive',
  'project_package',
  'manual',
  'git_repository',
  'registry',
] as const;
export type ProvenanceSourceKindId = (typeof PROVENANCE_SOURCE_KIND_ORDER)[number];
export const PROVENANCE_SOURCE_KIND_LABELS: Record<ProvenanceSourceKindId, string> = {
  local_directory: 'Local directory',
  archive: 'Archive',
  project_package: 'Project package',
  manual: 'Manual',
  git_repository: 'Git repository',
  registry: 'Registry',
};

/** Fixed WP09 advisory-kind order (`provenance.rs` `ADVISORY_KIND_ORDER`). */
export const ADVISORY_KIND_ORDER = ['advisory', 'revocation'] as const;
export type AdvisoryKindId = (typeof ADVISORY_KIND_ORDER)[number];
export const ADVISORY_KIND_LABELS: Record<AdvisoryKindId, string> = {
  advisory: 'Advisory',
  revocation: 'Revocation',
};
export const ADVISORY_KIND_ICONS: Record<AdvisoryKindId, string> = {
  advisory: 'ph-info',
  revocation: 'ph-prohibit',
};

/** Fixed WP09 advisory-severity order (`provenance.rs` `ADVISORY_SEVERITY_ORDER`). */
export const ADVISORY_SEVERITY_ORDER = ['info', 'low', 'medium', 'high', 'critical'] as const;
export type AdvisorySeverityId = (typeof ADVISORY_SEVERITY_ORDER)[number];
export const ADVISORY_SEVERITY_LABELS: Record<AdvisorySeverityId, string> = {
  info: 'Info',
  low: 'Low',
  medium: 'Medium',
  high: 'High',
  critical: 'Critical',
};
export const ADVISORY_SEVERITY_ICONS: Record<AdvisorySeverityId, string> = {
  info: 'ph-info',
  low: 'ph-info',
  medium: 'ph-warning',
  high: 'ph-warning-circle',
  critical: 'ph-warning-octagon',
};

export const EXTENSION_TOKEN_MAX_CHARS = 128;
export const EXTENSION_ID_MAX_CHARS = 64;
export const EXTENSION_NAME_MAX_CHARS = 80;
export const EXTENSION_DESCRIPTION_MAX_CHARS = 512;
export const EXTENSION_LICENSE_MAX_CHARS = 64;
export const EXTENSION_PERMISSION_TARGET_MAX_CHARS = 256;
export const EXTENSION_SCOPE_ID_MAX_CHARS = 64;
export const EXTENSION_PUBLISHER_MAX_CHARS = 64;
export const EXTENSION_SIGNER_MAX_CHARS = 64;
export const EXTENSION_MAX_SIGNERS = 4;
export const EXTENSION_ADVISORY_TOKEN_MAX_CHARS = 64;
export const EXTENSION_MAX_EXTENSIONS = 64;
export const EXTENSION_MAX_ADVISORIES = 64;
export const EXTENSION_MAX_ACTIVATIONS = 16;
export const EXTENSION_MAX_PERMISSIONS = 32;
export const EXTENSION_MAX_COMPATIBILITY_LABELS = 6;
export const EXTENSION_VERSION_PART_MAX = 999_999_999;

export interface ExtensionActivation {
  scope_kind: ScopeKindId;
  scope_id: string;
  state: ActivationStateId;
}

export interface ExtensionPermission {
  kind: PermissionKindId;
  target: string;
}

export interface ExtensionProvenance {
  trust_class: TrustClassId;
  source_kind: ProvenanceSourceKindId;
  publisher: string | null;
  signers: string[];
  license: string;
  integrity_digest_present: boolean;
  local_edited: boolean;
}

export interface ExtensionRecord {
  extension_id: string;
  version: string;
  extension_type: ExtensionTypeId;
  name: string;
  description: string;
  origin_kind: OriginKindId;
  install_state: ExtensionInstallStateId;
  install_scope: ExtensionInstallScopeId;
  activations: ExtensionActivation[];
  permission_review: PermissionReviewId;
  permissions: ExtensionPermission[];
  provenance: ExtensionProvenance | null;
  compatibility_labels: CompatibilityLabelId[];
}

export interface ExtensionAdvisory {
  advisory_id: string;
  extension_id: string;
  version: string;
  kind: AdvisoryKindId;
  severity: AdvisorySeverityId;
  reason: string;
  issuer: string;
}

export interface ExtensionReadModel {
  schema_version: 1;
  project_id: string;
  extensions: ExtensionRecord[];
  advisories: ExtensionAdvisory[];
}

const HOST_TOKEN_PATTERN = /^[A-Za-z0-9_.:-]+$/;
const EXTENSION_ID_PATTERN = /^[a-z0-9][a-z0-9._-]{0,63}$/;
const LICENSE_PATTERN = /^[A-Za-z0-9.+-]+$/;
const PERMISSION_TARGET_PATTERN = /^[A-Za-z0-9._:/*@%=,+~-]+$/;
const VERSION_PART_PATTERN = /^(0|[1-9][0-9]{0,8})$/;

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

function isHostToken(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    value.length <= max &&
    HOST_TOKEN_PATTERN.test(value)
  );
}

function isExtensionId(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    value.length <= EXTENSION_ID_MAX_CHARS &&
    EXTENSION_ID_PATTERN.test(value)
  );
}

function isBoundedText(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    value.length > 0 &&
    charCount(value) <= max &&
    !hasControlCharacters(value) &&
    value.trim() === value
  );
}

function parseSemver(value: unknown): [number, number, number] | null {
  if (typeof value !== 'string') {
    return null;
  }
  const parts = value.split('.');
  if (parts.length !== 3) {
    return null;
  }
  const numbers: number[] = [];
  for (const part of parts) {
    if (part.length === 0 || part.length > 9 || !VERSION_PART_PATTERN.test(part)) {
      return null;
    }
    const number = Number(part);
    if (!Number.isSafeInteger(number) || number > EXTENSION_VERSION_PART_MAX) {
      return null;
    }
    numbers.push(number);
  }
  return [numbers[0]!, numbers[1]!, numbers[2]!];
}

function compareSemver(left: [number, number, number], right: [number, number, number]): number {
  for (let index = 0; index < 3; index += 1) {
    if (left[index]! !== right[index]!) {
      return left[index]! - right[index]!;
    }
  }
  return 0;
}

function isPermissionTarget(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    value.length <= EXTENSION_PERMISSION_TARGET_MAX_CHARS &&
    PERMISSION_TARGET_PATTERN.test(value)
  );
}

function isLicense(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    value.length <= EXTENSION_LICENSE_MAX_CHARS &&
    LICENSE_PATTERN.test(value)
  );
}

function isLabel(value: unknown, list: readonly string[]): value is string {
  return typeof value === 'string' && list.includes(value);
}

const TOP_LEVEL_KEYS = ['schema_version', 'project_id', 'extensions', 'advisories'] as const;
const EXTENSION_KEYS = [
  'extension_id',
  'version',
  'extension_type',
  'name',
  'description',
  'origin_kind',
  'install_state',
  'install_scope',
  'activations',
  'permission_review',
  'permissions',
  'provenance',
  'compatibility_labels',
] as const;
const ACTIVATION_KEYS = ['scope_kind', 'scope_id', 'state'] as const;
const PERMISSION_KEYS = ['kind', 'target'] as const;
const PROVENANCE_KEYS = [
  'trust_class',
  'source_kind',
  'publisher',
  'signers',
  'license',
  'integrity_digest_present',
  'local_edited',
] as const;
const ADVISORY_KEYS = [
  'advisory_id',
  'extension_id',
  'version',
  'kind',
  'severity',
  'reason',
  'issuer',
] as const;

function parseActivations(input: unknown, projectId: string): ExtensionActivation[] | null {
  if (!Array.isArray(input) || input.length > EXTENSION_MAX_ACTIVATIONS) {
    return null;
  }
  const rows: ExtensionActivation[] = [];
  let previousRank = -1;
  let previousId = '';
  for (const raw of input) {
    if (!isRecord(raw) || !exactKeys(raw, ACTIVATION_KEYS)) {
      return null;
    }
    if (!isLabel(raw.scope_kind, SCOPE_KIND_ORDER)) {
      return null;
    }
    const scopeKind = raw.scope_kind as ScopeKindId;
    if (scopeKind === 'global') {
      return null;
    }
    if (!isHostToken(raw.scope_id, EXTENSION_SCOPE_ID_MAX_CHARS)) {
      return null;
    }
    const scopeId = raw.scope_id;
    if (scopeKind === 'project' && scopeId !== projectId) {
      return null;
    }
    if (!isLabel(raw.state, ACTIVATION_STATE_ORDER)) {
      return null;
    }
    const rank = SCOPE_KIND_ORDER.indexOf(scopeKind);
    if (rank < previousRank || (rank === previousRank && scopeId <= previousId)) {
      return null;
    }
    previousRank = rank;
    previousId = scopeId;
    rows.push({
      scope_kind: scopeKind,
      scope_id: scopeId,
      state: raw.state as ActivationStateId,
    });
  }
  return rows;
}

function parsePermissions(input: unknown): ExtensionPermission[] | null {
  if (!Array.isArray(input) || input.length > EXTENSION_MAX_PERMISSIONS) {
    return null;
  }
  const rows: ExtensionPermission[] = [];
  let previousRank = -1;
  let previousTarget = '';
  for (const raw of input) {
    if (!isRecord(raw) || !exactKeys(raw, PERMISSION_KEYS)) {
      return null;
    }
    if (!isLabel(raw.kind, PERMISSION_KIND_ORDER) || !isPermissionTarget(raw.target)) {
      return null;
    }
    const kind = raw.kind as PermissionKindId;
    const target = raw.target;
    const rank = PERMISSION_KIND_ORDER.indexOf(kind);
    if (rank < previousRank || (rank === previousRank && target <= previousTarget)) {
      return null;
    }
    previousRank = rank;
    previousTarget = target;
    rows.push({ kind, target });
  }
  return rows;
}

function parseProvenance(input: unknown): ExtensionProvenance | null | undefined {
  if (input === null) {
    return null;
  }
  if (!isRecord(input) || !exactKeys(input, PROVENANCE_KEYS)) {
    return undefined;
  }
  if (!isLabel(input.trust_class, TRUST_CLASS_ORDER)) {
    return undefined;
  }
  if (!isLabel(input.source_kind, PROVENANCE_SOURCE_KIND_ORDER)) {
    return undefined;
  }
  if (input.publisher !== null && !isHostToken(input.publisher, EXTENSION_PUBLISHER_MAX_CHARS)) {
    return undefined;
  }
  if (!Array.isArray(input.signers) || input.signers.length > EXTENSION_MAX_SIGNERS) {
    return undefined;
  }
  const signers: string[] = [];
  let previousSigner = '';
  for (const signer of input.signers) {
    if (!isHostToken(signer, EXTENSION_SIGNER_MAX_CHARS) || signer <= previousSigner) {
      return undefined;
    }
    previousSigner = signer;
    signers.push(signer);
  }
  if (!isLicense(input.license)) {
    return undefined;
  }
  if (
    typeof input.integrity_digest_present !== 'boolean' ||
    typeof input.local_edited !== 'boolean'
  ) {
    return undefined;
  }
  const trustClass = input.trust_class as TrustClassId;
  const publisher = input.publisher as string | null;
  if (trustClass === 'verified' && (publisher === null || signers.length === 0)) {
    return undefined;
  }
  if (trustClass === 'trusted_publisher' && publisher === null) {
    return undefined;
  }
  if (trustClass === 'modified' && !input.local_edited) {
    return undefined;
  }
  return {
    trust_class: trustClass,
    source_kind: input.source_kind as ProvenanceSourceKindId,
    publisher,
    signers,
    license: input.license,
    integrity_digest_present: input.integrity_digest_present,
    local_edited: input.local_edited,
  };
}

function parseCompatibilityLabels(input: unknown): CompatibilityLabelId[] | null {
  if (!Array.isArray(input) || input.length > EXTENSION_MAX_COMPATIBILITY_LABELS) {
    return null;
  }
  const labels: CompatibilityLabelId[] = [];
  let previousRank = -1;
  for (const raw of input) {
    if (!isLabel(raw, COMPATIBILITY_LABEL_ORDER)) {
      return null;
    }
    const label = raw as CompatibilityLabelId;
    const rank = COMPATIBILITY_LABEL_ORDER.indexOf(label);
    if (rank <= previousRank) {
      return null;
    }
    previousRank = rank;
    labels.push(label);
  }
  return labels;
}

function parseExtensionRow(input: unknown, projectId: string): ExtensionRecord | undefined {
  if (!isRecord(input) || !exactKeys(input, EXTENSION_KEYS)) {
    return undefined;
  }
  if (
    !isExtensionId(input.extension_id) ||
    parseSemver(input.version) === null ||
    !isLabel(input.extension_type, EXTENSION_TYPE_ORDER) ||
    !isBoundedText(input.name, EXTENSION_NAME_MAX_CHARS) ||
    !isBoundedText(input.description, EXTENSION_DESCRIPTION_MAX_CHARS) ||
    !isLabel(input.origin_kind, ORIGIN_KIND_ORDER) ||
    !isLabel(input.install_state, INSTALL_STATE_ORDER) ||
    input.install_state !== RECORDED_INSTALL_STATE ||
    !isLabel(input.install_scope, INSTALL_SCOPE_ORDER) ||
    !isLabel(input.permission_review, PERMISSION_REVIEW_ORDER)
  ) {
    return undefined;
  }
  const activations = parseActivations(input.activations, projectId);
  if (activations === null) {
    return undefined;
  }
  const permissions = parsePermissions(input.permissions);
  if (permissions === null) {
    return undefined;
  }
  const provenance = parseProvenance(input.provenance);
  if (provenance === undefined) {
    return undefined;
  }
  const compatibilityLabels = parseCompatibilityLabels(input.compatibility_labels);
  if (compatibilityLabels === null) {
    return undefined;
  }
  return {
    extension_id: input.extension_id,
    version: input.version as string,
    extension_type: input.extension_type as ExtensionTypeId,
    name: input.name,
    description: input.description,
    origin_kind: input.origin_kind as OriginKindId,
    install_state: input.install_state as ExtensionInstallStateId,
    install_scope: input.install_scope as ExtensionInstallScopeId,
    activations,
    permission_review: input.permission_review as PermissionReviewId,
    permissions,
    provenance,
    compatibility_labels: compatibilityLabels,
  };
}

function parseAdvisoryRow(input: unknown): ExtensionAdvisory | undefined {
  if (!isRecord(input) || !exactKeys(input, ADVISORY_KEYS)) {
    return undefined;
  }
  if (
    !isHostToken(input.advisory_id, EXTENSION_ADVISORY_TOKEN_MAX_CHARS) ||
    !isExtensionId(input.extension_id) ||
    parseSemver(input.version) === null ||
    !isLabel(input.kind, ADVISORY_KIND_ORDER) ||
    !isLabel(input.severity, ADVISORY_SEVERITY_ORDER) ||
    !isHostToken(input.reason, EXTENSION_ADVISORY_TOKEN_MAX_CHARS) ||
    !isHostToken(input.issuer, EXTENSION_ADVISORY_TOKEN_MAX_CHARS)
  ) {
    return undefined;
  }
  return {
    advisory_id: input.advisory_id,
    extension_id: input.extension_id,
    version: input.version as string,
    kind: input.kind as AdvisoryKindId,
    severity: input.severity as AdvisorySeverityId,
    reason: input.reason,
    issuer: input.issuer,
  };
}

/**
 * Strict fail-closed validation of the WP09/WP12 extension read model. Any
 * missing or extra key (including instruction-body or secret-shaped fields),
 * out-of-range value, duplicate or out-of-order row, unknown label, reserved
 * `disabled` install state, global activation scope, project-scope mismatch or
 * violated provenance invariant fails with `interface_extension_payload`
 * before render.
 */
export function parseExtensionReadModel(input: unknown): ParseResult<ExtensionReadModel> {
  const fail = { ok: false as const, label: EXTENSION_PAYLOAD_INVALID };
  if (!isRecord(input) || !exactKeys(input, TOP_LEVEL_KEYS)) {
    return fail;
  }
  if (input.schema_version !== EXTENSION_VIEW_CONTRACT_VERSION) {
    return fail;
  }
  if (!isHostToken(input.project_id, EXTENSION_TOKEN_MAX_CHARS) || input.project_id === 'global') {
    return fail;
  }
  if (!Array.isArray(input.extensions) || input.extensions.length > EXTENSION_MAX_EXTENSIONS) {
    return fail;
  }
  const extensions: ExtensionRecord[] = [];
  let previousId: string | null = null;
  let previousVersion: [number, number, number] | null = null;
  for (const raw of input.extensions) {
    const row = parseExtensionRow(raw, input.project_id);
    if (row === undefined) {
      return fail;
    }
    const version = parseSemver(row.version);
    if (version === null) {
      return fail;
    }
    if (previousId !== null) {
      if (row.extension_id < previousId) {
        return fail;
      }
      if (
        row.extension_id === previousId &&
        previousVersion !== null &&
        compareSemver(version, previousVersion) <= 0
      ) {
        return fail;
      }
    }
    previousId = row.extension_id;
    previousVersion = version;
    extensions.push(row);
  }
  if (!Array.isArray(input.advisories) || input.advisories.length > EXTENSION_MAX_ADVISORIES) {
    return fail;
  }
  const advisories: ExtensionAdvisory[] = [];
  let previousAdvisoryId = '';
  for (const raw of input.advisories) {
    const row = parseAdvisoryRow(raw);
    if (row === undefined) {
      return fail;
    }
    if (row.advisory_id <= previousAdvisoryId) {
      return fail;
    }
    previousAdvisoryId = row.advisory_id;
    advisories.push(row);
  }
  return {
    ok: true,
    value: {
      schema_version: EXTENSION_VIEW_CONTRACT_VERSION,
      project_id: input.project_id,
      extensions,
      advisories,
    },
  };
}

export interface ExtensionActivationRow {
  scopeKind: ScopeKindId;
  scopeKindLabel: string;
  scopeId: string;
  state: ActivationStateId;
  stateLabel: string;
  stateIcon: string;
}

export interface ExtensionPermissionRow {
  kind: PermissionKindId;
  kindLabel: string;
  target: string;
}

export interface ExtensionPermissionKindCount {
  kind: PermissionKindId;
  kindLabel: string;
  count: number;
}

export interface ExtensionAdvisoryRow {
  id: string;
  extensionId: string;
  version: string;
  target: string;
  kind: AdvisoryKindId;
  kindLabel: string;
  kindIcon: string;
  severity: AdvisorySeverityId;
  severityLabel: string;
  severityIcon: string;
  reason: string;
  issuer: string;
}

export interface ExtensionCompatibilityRow {
  id: CompatibilityLabelId;
  label: string;
  icon: string;
}

export interface ExtensionProvenanceView {
  trustClass: TrustClassId;
  trustClassLabel: string;
  trustClassIcon: string;
  effectiveTrustClass: TrustClassId | null;
  effectiveTrustClassLabel: string | null;
  effectiveTrustClassIcon: string | null;
  effectiveTrustForced: boolean;
  sourceKindLabel: string;
  publisher: string | null;
  signers: string[];
  license: string;
  integrityDigestPresent: boolean;
  localEdited: boolean;
}

export interface ExtensionRow {
  id: string;
  version: string;
  typeLabel: string;
  name: string;
  description: string;
  originLabel: string;
  installState: ExtensionInstallStateId;
  installStateLabel: string;
  installStateIcon: string;
  installScopeLabel: string;
  activations: ExtensionActivationRow[];
  activationSummary: ActivationSummaryId;
  activationSummaryLabel: string;
  activationSummaryIcon: string;
  permissionReview: PermissionReviewId;
  permissionReviewLabel: string;
  permissionReviewIcon: string;
  permissions: ExtensionPermissionRow[];
  permissionCount: number;
  permissionKindCounts: ExtensionPermissionKindCount[];
  provenance: ExtensionProvenanceView | null;
  compatibilityLabels: ExtensionCompatibilityRow[];
  advisories: ExtensionAdvisoryRow[];
  revocationMatched: boolean;
}

export interface ExtensionView {
  extensionCount: number;
  extensions: ExtensionRow[];
  advisoryCount: number;
  advisories: ExtensionAdvisoryRow[];
}

function advisoryViewRow(row: ExtensionAdvisory): ExtensionAdvisoryRow {
  return {
    id: row.advisory_id,
    extensionId: row.extension_id,
    version: row.version,
    target: `${row.extension_id}@${row.version}`,
    kind: row.kind,
    kindLabel: ADVISORY_KIND_LABELS[row.kind],
    kindIcon: ADVISORY_KIND_ICONS[row.kind],
    severity: row.severity,
    severityLabel: ADVISORY_SEVERITY_LABELS[row.severity],
    severityIcon: ADVISORY_SEVERITY_ICONS[row.severity],
    reason: row.reason,
    issuer: row.issuer,
  };
}

/** Activation summary precedence over the recorded scopes. */
export function activationSummaryFor(
  activations: readonly ExtensionActivation[],
): ActivationSummaryId {
  if (activations.some((row) => row.state === 'revoked')) {
    return 'revoked';
  }
  if (activations.some((row) => row.state === 'active')) {
    return 'active';
  }
  if (activations.some((row) => row.state === 'deactivated')) {
    return 'deactivated';
  }
  return 'none';
}

export function buildExtensionView(model: ExtensionReadModel): ExtensionView {
  const advisories = model.advisories.map(advisoryViewRow);
  const extensions: ExtensionRow[] = model.extensions.map((row) => {
    const matching = model.advisories
      .filter(
        (advisory) =>
          advisory.extension_id === row.extension_id && advisory.version === row.version,
      )
      .map(advisoryViewRow);
    const revocationMatched = matching.some((advisory) => advisory.kind === 'revocation');
    const activationSummary = activationSummaryFor(row.activations);
    const kindCounts: ExtensionPermissionKindCount[] = [];
    for (const kind of PERMISSION_KIND_ORDER) {
      const count = row.permissions.filter((permission) => permission.kind === kind).length;
      if (count > 0) {
        kindCounts.push({ kind, kindLabel: PERMISSION_KIND_LABELS[kind], count });
      }
    }
    let provenance: ExtensionProvenanceView | null = null;
    if (row.provenance !== null) {
      const effectiveTrustClass: TrustClassId = revocationMatched
        ? 'quarantined'
        : row.provenance.trust_class;
      provenance = {
        trustClass: row.provenance.trust_class,
        trustClassLabel: TRUST_CLASS_LABELS[row.provenance.trust_class],
        trustClassIcon: TRUST_CLASS_ICONS[row.provenance.trust_class],
        effectiveTrustClass,
        effectiveTrustClassLabel: TRUST_CLASS_LABELS[effectiveTrustClass],
        effectiveTrustClassIcon: TRUST_CLASS_ICONS[effectiveTrustClass],
        effectiveTrustForced: revocationMatched,
        sourceKindLabel: PROVENANCE_SOURCE_KIND_LABELS[row.provenance.source_kind],
        publisher: row.provenance.publisher,
        signers: [...row.provenance.signers],
        license: row.provenance.license,
        integrityDigestPresent: row.provenance.integrity_digest_present,
        localEdited: row.provenance.local_edited,
      };
    }
    return {
      id: row.extension_id,
      version: row.version,
      typeLabel: EXTENSION_TYPE_LABELS[row.extension_type],
      name: row.name,
      description: row.description,
      originLabel: ORIGIN_KIND_LABELS[row.origin_kind],
      installState: row.install_state,
      installStateLabel: INSTALL_STATE_LABELS[row.install_state],
      installStateIcon: INSTALL_STATE_ICONS[row.install_state],
      installScopeLabel: INSTALL_SCOPE_LABELS[row.install_scope],
      activations: row.activations.map((activation) => ({
        scopeKind: activation.scope_kind,
        scopeKindLabel: SCOPE_KIND_LABELS[activation.scope_kind],
        scopeId: activation.scope_id,
        state: activation.state,
        stateLabel: ACTIVATION_STATE_LABELS[activation.state],
        stateIcon: ACTIVATION_STATE_ICONS[activation.state],
      })),
      activationSummary,
      activationSummaryLabel: ACTIVATION_SUMMARY_LABELS[activationSummary],
      activationSummaryIcon: ACTIVATION_SUMMARY_ICONS[activationSummary],
      permissionReview: row.permission_review,
      permissionReviewLabel: PERMISSION_REVIEW_LABELS[row.permission_review],
      permissionReviewIcon: PERMISSION_REVIEW_ICONS[row.permission_review],
      permissions: row.permissions.map((permission) => ({
        kind: permission.kind,
        kindLabel: PERMISSION_KIND_LABELS[permission.kind],
        target: permission.target,
      })),
      permissionCount: row.permissions.length,
      permissionKindCounts: kindCounts,
      provenance,
      compatibilityLabels: row.compatibility_labels.map((label) => ({
        id: label,
        label: COMPATIBILITY_LABEL_LABELS[label],
        icon: COMPATIBILITY_LABEL_ICONS[label],
      })),
      advisories: matching,
      revocationMatched,
    };
  });
  return {
    extensionCount: extensions.length,
    extensions,
    advisoryCount: advisories.length,
    advisories,
  };
}
