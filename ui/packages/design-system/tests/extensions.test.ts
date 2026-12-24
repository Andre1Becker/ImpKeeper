import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  ACTIVATION_STATE_ICONS,
  ACTIVATION_STATE_LABELS,
  ACTIVATION_STATE_ORDER,
  ACTIVATION_SUMMARY_ICONS,
  ACTIVATION_SUMMARY_IDS,
  ACTIVATION_SUMMARY_LABELS,
  ADVISORY_KIND_ICONS,
  ADVISORY_KIND_LABELS,
  ADVISORY_KIND_ORDER,
  ADVISORY_SEVERITY_ICONS,
  ADVISORY_SEVERITY_LABELS,
  ADVISORY_SEVERITY_ORDER,
  COMPATIBILITY_LABEL_ICONS,
  COMPATIBILITY_LABEL_LABELS,
  COMPATIBILITY_LABEL_ORDER,
  EXTENSION_ADVISORY_TOKEN_MAX_CHARS,
  EXTENSION_DESCRIPTION_MAX_CHARS,
  EXTENSION_ID_MAX_CHARS,
  EXTENSION_LICENSE_MAX_CHARS,
  EXTENSION_MAX_ACTIVATIONS,
  EXTENSION_MAX_ADVISORIES,
  EXTENSION_MAX_COMPATIBILITY_LABELS,
  EXTENSION_MAX_EXTENSIONS,
  EXTENSION_MAX_PERMISSIONS,
  EXTENSION_MAX_SIGNERS,
  EXTENSION_NAME_MAX_CHARS,
  EXTENSION_PAYLOAD_INVALID,
  EXTENSION_PERMISSION_TARGET_MAX_CHARS,
  EXTENSION_PUBLISHER_MAX_CHARS,
  EXTENSION_SCOPE_ID_MAX_CHARS,
  EXTENSION_SIGNER_MAX_CHARS,
  EXTENSION_TOKEN_MAX_CHARS,
  EXTENSION_TYPE_LABELS,
  EXTENSION_TYPE_ORDER,
  EXTENSION_VERSION_PART_MAX,
  EXTENSION_VIEW_CONTRACT_VERSION,
  INSTALL_SCOPE_LABELS,
  INSTALL_SCOPE_ORDER,
  INSTALL_STATE_ICONS,
  INSTALL_STATE_LABELS,
  INSTALL_STATE_ORDER,
  ORIGIN_KIND_LABELS,
  ORIGIN_KIND_ORDER,
  PERMISSION_KIND_LABELS,
  PERMISSION_KIND_ORDER,
  PERMISSION_REVIEW_ICONS,
  PERMISSION_REVIEW_LABELS,
  PERMISSION_REVIEW_ORDER,
  PROVENANCE_SOURCE_KIND_LABELS,
  PROVENANCE_SOURCE_KIND_ORDER,
  RECORDED_INSTALL_STATE,
  SCOPE_KIND_LABELS,
  SCOPE_KIND_ORDER,
  TRUST_CLASS_ICONS,
  TRUST_CLASS_LABELS,
  TRUST_CLASS_ORDER,
  activationSummaryFor,
  buildExtensionView,
  parseExtensionReadModel,
  type ExtensionReadModel,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const manifestSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-extensions/src/manifest.rs'),
  'utf8',
);
const catalogSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-extensions/src/catalog.rs'),
  'utf8',
);
const scopeSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-extensions/src/scope.rs'),
  'utf8',
);
const provenanceSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-extensions/src/provenance.rs'),
  'utf8',
);

function rustConst(source: string, name: string): string {
  const match = new RegExp(`(?:pub )?const ${name}: [a-z0-9]+ = ([\\d_]+);`).exec(source);
  if (!match) {
    throw new Error(`missing Rust constant ${name}`);
  }
  return match[1]!.replace(/_/g, '');
}

function rustAsStrMap(source: string, enumName: string): Record<string, string> {
  const implMatch = new RegExp(
    `impl ${enumName} \\{[\\s\\S]*?pub fn as_str\\(self\\) -> &'static str \\{([\\s\\S]*?)\\n    \\}`,
  ).exec(source);
  if (!implMatch) {
    throw new Error(`missing Rust as_str for ${enumName}`);
  }
  const map: Record<string, string> = {};
  for (const entry of implMatch[1]!.matchAll(/Self::([A-Za-z0-9]+) => "([a-z0-9_]+)"/g)) {
    map[entry[1]!] = entry[2]!;
  }
  return map;
}

function rustEnumLabels(source: string, enumName: string): string[] {
  const match = new RegExp(`pub enum ${enumName} \\{([\\s\\S]*?)\\}`).exec(source);
  if (!match) {
    throw new Error(`missing Rust enum ${enumName}`);
  }
  const map = rustAsStrMap(source, enumName);
  return [...match[1]!.matchAll(/\b([A-Z][A-Za-z0-9]*),/g)].map((entry) => {
    const label = map[entry[1]!];
    if (label === undefined) {
      throw new Error(`missing as_str arm for ${enumName}::${entry[1]}`);
    }
    return label;
  });
}

function rustOrderLabels(source: string, enumName: string, constName: string): string[] {
  const match = new RegExp(
    `pub const ${constName}: \\[${enumName}; \\d+\\] =\\s*\\[([\\s\\S]*?)\\];`,
  ).exec(source);
  if (!match) {
    throw new Error(`missing Rust order constant ${constName}`);
  }
  const map = rustAsStrMap(source, enumName);
  return [...match[1]!.matchAll(new RegExp(`${enumName}::([A-Za-z0-9]+)`, 'g'))].map((entry) => {
    const label = map[entry[1]!];
    if (label === undefined) {
      throw new Error(`missing as_str arm for ${enumName}::${entry[1]}`);
    }
    return label;
  });
}

const CANARY = 'canary-extension-instruction-body-4f8a2b';

function validModel(): ExtensionReadModel {
  return {
    schema_version: 1,
    project_id: 'project-test',
    extensions: [
      {
        extension_id: 'plugin-cache-warmer',
        version: '0.3.0',
        extension_type: 'plugin',
        name: 'Cache Warmer',
        description: 'Pre-loads recorded cache metadata.',
        origin_kind: 'archive',
        install_state: 'installed_disabled',
        install_scope: 'project',
        activations: [
          { scope_kind: 'project', scope_id: 'project-test', state: 'revoked' },
          { scope_kind: 'task', scope_id: 'task-one', state: 'active' },
        ],
        permission_review: 'reviewed',
        permissions: [
          { kind: 'file_read', target: 'src/**' },
          { kind: 'network', target: 'localhost' },
          { kind: 'network', target: 'registry.local' },
        ],
        provenance: {
          trust_class: 'verified',
          source_kind: 'registry',
          publisher: 'publisher-one',
          signers: ['signer-a', 'signer-b'],
          license: 'Apache-2.0',
          integrity_digest_present: true,
          local_edited: false,
        },
        compatibility_labels: ['fully_compatible', 'adapted'],
      },
      {
        extension_id: 'skill-diff-reviewer',
        version: '1.2.0',
        extension_type: 'skill',
        name: 'Diff Reviewer',
        description: 'Reviews recorded diffs against project conventions.',
        origin_kind: 'local_directory',
        install_state: 'installed_disabled',
        install_scope: 'project',
        activations: [{ scope_kind: 'project', scope_id: 'project-test', state: 'active' }],
        permission_review: 'reviewed',
        permissions: [{ kind: 'file_read', target: 'src/**' }],
        provenance: {
          trust_class: 'modified',
          source_kind: 'local_directory',
          publisher: null,
          signers: [],
          license: 'MIT',
          integrity_digest_present: false,
          local_edited: true,
        },
        compatibility_labels: [],
      },
    ],
    advisories: [
      {
        advisory_id: 'advisory-001',
        extension_id: 'skill-diff-reviewer',
        version: '1.2.0',
        kind: 'advisory',
        severity: 'medium',
        reason: 'deprecated-api',
        issuer: 'tidepool-registry',
      },
      {
        advisory_id: 'revocation-001',
        extension_id: 'plugin-cache-warmer',
        version: '0.3.0',
        kind: 'revocation',
        severity: 'critical',
        reason: 'malicious-behavior',
        issuer: 'tidepool-security',
      },
    ],
  };
}

function malformed(mutate: (model: Record<string, unknown>) => void): unknown {
  const model = structuredClone(validModel()) as unknown as Record<string, unknown>;
  mutate(model);
  return model;
}

function extensionRow(m: Record<string, unknown>, index = 0): Record<string, unknown> {
  return (m.extensions as Record<string, unknown>[])[index] as Record<string, unknown>;
}

function activationRow(m: Record<string, unknown>, index = 0): Record<string, unknown> {
  return (extensionRow(m).activations as Record<string, unknown>[])[index] as Record<
    string,
    unknown
  >;
}

function permissionRow(m: Record<string, unknown>, index = 0): Record<string, unknown> {
  return (extensionRow(m).permissions as Record<string, unknown>[])[index] as Record<
    string,
    unknown
  >;
}

function provenanceOf(m: Record<string, unknown>): Record<string, unknown> {
  return extensionRow(m).provenance as Record<string, unknown>;
}

function advisoryRow(m: Record<string, unknown>, index = 0): Record<string, unknown> {
  return (m.advisories as Record<string, unknown>[])[index] as Record<string, unknown>;
}

const invalid = { ok: false, label: EXTENSION_PAYLOAD_INVALID };

describe('WP09/WP12 extension read-model contract binding', () => {
  it('matches the WP09 Rust vocabulary and records the UI-defined label vocabulary', () => {
    expect(EXTENSION_VIEW_CONTRACT_VERSION).toBe(1);
    expect(EXTENSION_PAYLOAD_INVALID).toBe('interface_extension_payload');

    expect([...EXTENSION_TYPE_ORDER]).toEqual(
      rustOrderLabels(manifestSource, 'ExtensionType', 'EXTENSION_TYPE_ORDER'),
    );
    expect(EXTENSION_TYPE_ORDER).toHaveLength(15);
    expect([...ORIGIN_KIND_ORDER]).toEqual(
      rustOrderLabels(manifestSource, 'OriginKind', 'ORIGIN_KIND_ORDER'),
    );
    expect(ORIGIN_KIND_ORDER).toHaveLength(4);
    expect([...PERMISSION_KIND_ORDER]).toEqual(
      rustOrderLabels(manifestSource, 'PermissionKind', 'PERMISSION_KIND_ORDER'),
    );
    expect(PERMISSION_KIND_ORDER).toHaveLength(9);
    expect([...INSTALL_STATE_ORDER]).toEqual(rustEnumLabels(catalogSource, 'InstallState'));
    expect(INSTALL_STATE_ORDER).toEqual(['installed_disabled', 'disabled']);
    expect(RECORDED_INSTALL_STATE).toBe('installed_disabled');
    expect([...INSTALL_SCOPE_ORDER]).toEqual(rustEnumLabels(catalogSource, 'InstallScope'));
    expect([...SCOPE_KIND_ORDER]).toEqual(
      rustOrderLabels(scopeSource, 'ScopeKind', 'SCOPE_KIND_ORDER'),
    );
    expect(SCOPE_KIND_ORDER).toHaveLength(7);
    expect([...ACTIVATION_STATE_ORDER]).toEqual(
      rustOrderLabels(scopeSource, 'ActivationState', 'ACTIVATION_STATE_ORDER'),
    );
    expect(ACTIVATION_STATE_ORDER).toHaveLength(3);
    expect([...TRUST_CLASS_ORDER]).toEqual(
      rustOrderLabels(provenanceSource, 'TrustClass', 'TRUST_CLASS_ORDER'),
    );
    expect(TRUST_CLASS_ORDER).toHaveLength(7);
    expect([...COMPATIBILITY_LABEL_ORDER]).toEqual(
      rustOrderLabels(provenanceSource, 'CompatibilityLabel', 'COMPATIBILITY_LABEL_ORDER'),
    );
    expect(COMPATIBILITY_LABEL_ORDER).toHaveLength(6);
    expect([...PROVENANCE_SOURCE_KIND_ORDER]).toEqual(
      rustOrderLabels(provenanceSource, 'ProvenanceSourceKind', 'PROVENANCE_SOURCE_KIND_ORDER'),
    );
    expect(PROVENANCE_SOURCE_KIND_ORDER).toHaveLength(6);
    expect([...ADVISORY_KIND_ORDER]).toEqual(
      rustOrderLabels(provenanceSource, 'AdvisoryKind', 'ADVISORY_KIND_ORDER'),
    );
    expect(ADVISORY_KIND_ORDER).toHaveLength(2);
    expect([...ADVISORY_SEVERITY_ORDER]).toEqual(
      rustOrderLabels(provenanceSource, 'AdvisorySeverity', 'ADVISORY_SEVERITY_ORDER'),
    );
    expect(ADVISORY_SEVERITY_ORDER).toHaveLength(5);

    // UI-defined fixture vocabulary with no Rust enum source.
    expect([...PERMISSION_REVIEW_ORDER]).toEqual(['unreviewed', 'reviewed']);
    expect([...ACTIVATION_SUMMARY_IDS]).toEqual(['revoked', 'active', 'deactivated', 'none']);

    expect(Object.keys(EXTENSION_TYPE_LABELS)).toEqual([...EXTENSION_TYPE_ORDER]);
    expect(Object.keys(ORIGIN_KIND_LABELS)).toEqual([...ORIGIN_KIND_ORDER]);
    expect(Object.keys(PERMISSION_KIND_LABELS)).toEqual([...PERMISSION_KIND_ORDER]);
    expect(Object.keys(INSTALL_STATE_LABELS)).toEqual([...INSTALL_STATE_ORDER]);
    expect(Object.keys(INSTALL_STATE_ICONS)).toEqual([...INSTALL_STATE_ORDER]);
    expect(Object.keys(INSTALL_SCOPE_LABELS)).toEqual([...INSTALL_SCOPE_ORDER]);
    expect(Object.keys(SCOPE_KIND_LABELS)).toEqual([...SCOPE_KIND_ORDER]);
    expect(Object.keys(ACTIVATION_STATE_LABELS)).toEqual([...ACTIVATION_STATE_ORDER]);
    expect(Object.keys(ACTIVATION_STATE_ICONS)).toEqual([...ACTIVATION_STATE_ORDER]);
    expect(Object.keys(ACTIVATION_SUMMARY_LABELS)).toEqual([...ACTIVATION_SUMMARY_IDS]);
    expect(Object.keys(ACTIVATION_SUMMARY_ICONS)).toEqual([...ACTIVATION_SUMMARY_IDS]);
    expect(Object.keys(PERMISSION_REVIEW_LABELS)).toEqual([...PERMISSION_REVIEW_ORDER]);
    expect(Object.keys(PERMISSION_REVIEW_ICONS)).toEqual([...PERMISSION_REVIEW_ORDER]);
    expect(Object.keys(TRUST_CLASS_LABELS)).toEqual([...TRUST_CLASS_ORDER]);
    expect(Object.keys(TRUST_CLASS_ICONS)).toEqual([...TRUST_CLASS_ORDER]);
    expect(Object.keys(COMPATIBILITY_LABEL_LABELS)).toEqual([...COMPATIBILITY_LABEL_ORDER]);
    expect(Object.keys(COMPATIBILITY_LABEL_ICONS)).toEqual([...COMPATIBILITY_LABEL_ORDER]);
    expect(Object.keys(PROVENANCE_SOURCE_KIND_LABELS)).toEqual([...PROVENANCE_SOURCE_KIND_ORDER]);
    expect(Object.keys(ADVISORY_KIND_LABELS)).toEqual([...ADVISORY_KIND_ORDER]);
    expect(Object.keys(ADVISORY_KIND_ICONS)).toEqual([...ADVISORY_KIND_ORDER]);
    expect(Object.keys(ADVISORY_SEVERITY_LABELS)).toEqual([...ADVISORY_SEVERITY_ORDER]);
    expect(Object.keys(ADVISORY_SEVERITY_ICONS)).toEqual([...ADVISORY_SEVERITY_ORDER]);

    expect(EXTENSION_ID_MAX_CHARS).toBe(Number(rustConst(manifestSource, 'MAX_ID_CHARS')));
    expect(EXTENSION_NAME_MAX_CHARS).toBe(Number(rustConst(manifestSource, 'MAX_NAME_CHARS')));
    expect(EXTENSION_DESCRIPTION_MAX_CHARS).toBe(
      Number(rustConst(manifestSource, 'MAX_DESCRIPTION_CHARS')),
    );
    expect(EXTENSION_LICENSE_MAX_CHARS).toBe(
      Number(rustConst(manifestSource, 'MAX_LICENSE_CHARS')),
    );
    expect(EXTENSION_PERMISSION_TARGET_MAX_CHARS).toBe(
      Number(rustConst(manifestSource, 'MAX_PERMISSION_TARGET_CHARS')),
    );
    expect(EXTENSION_MAX_PERMISSIONS).toBe(Number(rustConst(manifestSource, 'MAX_PERMISSIONS')));
    expect(EXTENSION_VERSION_PART_MAX).toBe(Number(rustConst(manifestSource, 'MAX_VERSION_PART')));
    expect(EXTENSION_SCOPE_ID_MAX_CHARS).toBe(Number(rustConst(scopeSource, 'MAX_SCOPE_ID_CHARS')));
    expect(EXTENSION_MAX_SIGNERS).toBe(Number(rustConst(provenanceSource, 'MAX_SIGNATURES')));
    expect(EXTENSION_SIGNER_MAX_CHARS).toBe(
      Number(rustConst(provenanceSource, 'MAX_SIGNER_CHARS')),
    );
    expect(EXTENSION_PUBLISHER_MAX_CHARS).toBe(
      Number(rustConst(provenanceSource, 'MAX_PUBLISHER_CHARS')),
    );
    expect(EXTENSION_ADVISORY_TOKEN_MAX_CHARS).toBe(
      Number(rustConst(provenanceSource, 'MAX_ADVISORY_ID_CHARS')),
    );
    expect(EXTENSION_TOKEN_MAX_CHARS).toBe(128);
    expect(EXTENSION_MAX_EXTENSIONS).toBe(64);
    expect(EXTENSION_MAX_ADVISORIES).toBe(64);
    expect(EXTENSION_MAX_ACTIVATIONS).toBe(16);
    expect(EXTENSION_MAX_COMPATIBILITY_LABELS).toBe(6);
  });

  it('parses a valid read model and preserves sorted rows, provenance null and empty lists', () => {
    const parsed = parseExtensionReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.schema_version).toBe(1);
      expect(parsed.value.extensions.map((row) => row.extension_id)).toEqual([
        'plugin-cache-warmer',
        'skill-diff-reviewer',
      ]);
      expect(parsed.value.advisories.map((row) => row.advisory_id)).toEqual([
        'advisory-001',
        'revocation-001',
      ]);
    }
    const sparse = validModel();
    sparse.extensions = [
      {
        extension_id: 'theme-contrast',
        version: '2.0.0',
        extension_type: 'theme',
        name: 'Contrast Theme',
        description: 'Recorded contrast theme metadata.',
        origin_kind: 'manual',
        install_state: 'installed_disabled',
        install_scope: 'global',
        activations: [],
        permission_review: 'unreviewed',
        permissions: [],
        provenance: null,
        compatibility_labels: [],
      },
    ];
    sparse.advisories = [];
    expect(parseExtensionReadModel(sparse).ok).toBe(true);
    const numericOrder = validModel();
    numericOrder.extensions = [
      { ...validModel().extensions[1]!, extension_id: 'tool-alpha', version: '1.2.0' },
      { ...validModel().extensions[1]!, extension_id: 'tool-alpha', version: '1.10.0' },
    ];
    numericOrder.advisories = [];
    expect(parseExtensionReadModel(numericOrder).ok).toBe(true);
    const reversedNumeric = structuredClone(numericOrder);
    reversedNumeric.extensions = [numericOrder.extensions[1]!, numericOrder.extensions[0]!];
    expect(parseExtensionReadModel(reversedNumeric)).toEqual(invalid);
  });

  it('rejects malformed top-level and extension row payloads fail-closed', () => {
    expect(parseExtensionReadModel(null)).toEqual(invalid);
    expect(parseExtensionReadModel([])).toEqual(invalid);
    expect(parseExtensionReadModel({})).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (m.extra = true)))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (m.schema_version = 2)))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (m.project_id = 'global')))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (m.project_id = 'bad id')))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (m.project_id = 'p'.repeat(129))))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (m.extensions = 'none')))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (m.advisories = null)))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (m.extensions = []))).ok).toBe(true);

    const row = (m: Record<string, unknown>) => extensionRow(m);
    expect(parseExtensionReadModel(malformed((m) => (row(m).extra = true)))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => delete row(m).name))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => delete row(m).provenance))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (row(m).extension_id = 'BadId')))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (row(m).extension_id = '.hidden')))).toEqual(
      invalid,
    );
    expect(
      parseExtensionReadModel(malformed((m) => (row(m).extension_id = 'a'.repeat(65)))),
    ).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (row(m).version = '01.0.0')))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (row(m).version = '1.0')))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (row(m).version = '1.0.0-rc')))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (row(m).version = '1.0.1000000000')))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (row(m).extension_type = 'widget')))).toEqual(
      invalid,
    );
    expect(
      parseExtensionReadModel(malformed((m) => (row(m).origin_kind = 'git_repository'))),
    ).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (row(m).name = '')))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (row(m).name = ' Bad')))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (row(m).name = 'Bad\u0085name')))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (row(m).name = 'n'.repeat(81))))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (row(m).description = '')))).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (row(m).description = 'a\nb')))).toEqual(
      invalid,
    );
    expect(
      parseExtensionReadModel(malformed((m) => (row(m).description = 'd'.repeat(513)))),
    ).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (row(m).install_state = 'disabled')))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (row(m).install_state = 'active')))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (row(m).install_scope = 'agent')))).toEqual(
      invalid,
    );
    expect(
      parseExtensionReadModel(malformed((m) => (row(m).permission_review = 'pending'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          m.extensions = [extensionRow(m), { ...extensionRow(m), version: '0.3.0' }];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          const rows = m.extensions as unknown[];
          m.extensions = [rows[1], rows[0]];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          m.extensions = [extensionRow(m), { ...extensionRow(m), version: '0.2.0' }];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          m.extensions = Array.from({ length: EXTENSION_MAX_EXTENSIONS + 1 }, (_, index) => ({
            ...extensionRow(m),
            extension_id: `ext-${String(index).padStart(3, '0')}`,
            version: '1.0.0',
          }));
        }),
      ),
    ).toEqual(invalid);
  });

  it('rejects malformed activation, permission and compatibility lists and lifecycle rules', () => {
    expect(
      parseExtensionReadModel(
        malformed(
          (m) => ((extensionRow(m).activations as Record<string, unknown>[])[0]!.extra = 1),
        ),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => ((extensionRow(m).activations as unknown[])[0] = 'project')),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (activationRow(m).scope_kind = 'global'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (activationRow(m).scope_kind = 'tenant'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (activationRow(m).scope_id = 'project-other'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (activationRow(m).scope_id = 'bad id'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (activationRow(m).scope_id = 's'.repeat(65)))),
    ).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (activationRow(m).state = 'paused')))).toEqual(
      invalid,
    );
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          extensionRow(m).activations = [
            { scope_kind: 'task', scope_id: 'task-one', state: 'active' },
            { scope_kind: 'project', scope_id: 'project-test', state: 'active' },
          ];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          extensionRow(m).activations = [
            { scope_kind: 'project', scope_id: 'project-test', state: 'active' },
            { scope_kind: 'project', scope_id: 'project-test', state: 'revoked' },
          ];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          extensionRow(m).activations = Array.from(
            { length: EXTENSION_MAX_ACTIVATIONS + 1 },
            (_, index) => ({
              scope_kind: 'task',
              scope_id: `task-${String(index).padStart(3, '0')}`,
              state: 'active',
            }),
          );
        }),
      ),
    ).toEqual(invalid);

    expect(parseExtensionReadModel(malformed((m) => (permissionRow(m).extra = true)))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (permissionRow(m).kind = 'camera')))).toEqual(
      invalid,
    );
    expect(
      parseExtensionReadModel(malformed((m) => (permissionRow(m).target = 'bad target'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (permissionRow(m).target = 't'.repeat(257)))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          extensionRow(m).permissions = [
            { kind: 'network', target: 'localhost' },
            { kind: 'file_read', target: 'src/**' },
          ];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          extensionRow(m).permissions = [
            { kind: 'network', target: 'registry.local' },
            { kind: 'network', target: 'localhost' },
          ];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          extensionRow(m).permissions = [
            { kind: 'file_read', target: 'src/**' },
            { kind: 'file_read', target: 'src/**' },
          ];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          extensionRow(m).permissions = Array.from(
            { length: EXTENSION_MAX_PERMISSIONS + 1 },
            (_, index) => ({
              kind: 'file_read',
              target: `src/file-${String(index).padStart(3, '0')}`,
            }),
          );
        }),
      ),
    ).toEqual(invalid);

    expect(
      parseExtensionReadModel(
        malformed(
          (m) => (extensionRow(m).compatibility_labels = ['fully_compatible', 'fully_compatible']),
        ),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => (extensionRow(m).compatibility_labels = ['adapted', 'fully_compatible'])),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (extensionRow(m).compatibility_labels = ['great']))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (extensionRow(m).compatibility_labels = [1]))),
    ).toEqual(invalid);
  });

  it('rejects malformed provenance, provenance invariants and advisory rows', () => {
    expect(
      parseExtensionReadModel(malformed((m) => (extensionRow(m).provenance = 'verified'))),
    ).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (provenanceOf(m).extra = 1)))).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (provenanceOf(m).trust_class = 'trusted'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (provenanceOf(m).source_kind = 'url'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (provenanceOf(m).publisher = 'bad publisher'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (provenanceOf(m).publisher = 'p'.repeat(65)))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => (provenanceOf(m).signers = ['signer-b', 'signer-a'])),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => (provenanceOf(m).signers = ['signer-a', 'signer-a'])),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => (provenanceOf(m).signers = ['s1', 's2', 's3', 's4', 's5'])),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (provenanceOf(m).license = 'MIT OR Apache'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (provenanceOf(m).license = 'L'.repeat(65)))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (provenanceOf(m).integrity_digest_present = 'yes'))),
    ).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (provenanceOf(m).local_edited = 1)))).toEqual(
      invalid,
    );
    // verified requires a publisher and at least one signer.
    expect(parseExtensionReadModel(malformed((m) => (provenanceOf(m).publisher = null)))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (provenanceOf(m).signers = [])))).toEqual(
      invalid,
    );
    // trusted_publisher requires a publisher.
    const trustedNoPublisher = validModel();
    trustedNoPublisher.extensions[0]!.provenance = {
      ...trustedNoPublisher.extensions[0]!.provenance!,
      trust_class: 'trusted_publisher',
      publisher: null,
      signers: [],
    };
    expect(parseExtensionReadModel(trustedNoPublisher)).toEqual(invalid);
    // modified requires local_edited true.
    const modifiedNotEdited = validModel();
    modifiedNotEdited.extensions[1]!.provenance!.local_edited = false;
    expect(parseExtensionReadModel(modifiedNotEdited)).toEqual(invalid);

    expect(parseExtensionReadModel(malformed((m) => (advisoryRow(m).extra = true)))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => delete advisoryRow(m).reason))).toEqual(
      invalid,
    );
    expect(
      parseExtensionReadModel(malformed((m) => (advisoryRow(m).advisory_id = 'bad id'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (advisoryRow(m).extension_id = 'BadId'))),
    ).toEqual(invalid);
    expect(parseExtensionReadModel(malformed((m) => (advisoryRow(m).version = '1.0')))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (advisoryRow(m).kind = 'warning')))).toEqual(
      invalid,
    );
    expect(parseExtensionReadModel(malformed((m) => (advisoryRow(m).severity = 'urgent')))).toEqual(
      invalid,
    );
    expect(
      parseExtensionReadModel(malformed((m) => (advisoryRow(m).reason = 'bad reason'))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(malformed((m) => (advisoryRow(m).issuer = 'i'.repeat(65)))),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          const rows = m.advisories as unknown[];
          m.advisories = [rows[1], rows[0]];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          m.advisories = [advisoryRow(m), { ...advisoryRow(m), reason: 'other' }];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseExtensionReadModel(
        malformed((m) => {
          m.advisories = Array.from({ length: EXTENSION_MAX_ADVISORIES + 1 }, (_, index) => ({
            ...advisoryRow(m),
            advisory_id: `adv-${String(index).padStart(3, '0')}`,
          }));
        }),
      ),
    ).toEqual(invalid);
  });

  it('refuses instruction-body and secret-shaped extra keys with a canary string without echoing it', () => {
    const topLevel = malformed((m) => (m.instruction_body = CANARY));
    const result = parseExtensionReadModel(topLevel);
    expect(result).toEqual(invalid);
    expect(JSON.stringify(result)).not.toContain(CANARY);
    const rowBody = malformed((m) => (extensionRow(m).instruction_body = CANARY));
    expect(parseExtensionReadModel(rowBody)).toEqual(invalid);
    const rowScript = malformed((m) => (extensionRow(m).script = CANARY));
    expect(parseExtensionReadModel(rowScript)).toEqual(invalid);
    const signatureBytes = malformed((m) => (provenanceOf(m).signature_bytes = CANARY));
    const signatureResult = parseExtensionReadModel(signatureBytes);
    expect(signatureResult).toEqual(invalid);
    expect(JSON.stringify(signatureResult)).not.toContain(CANARY);
    const secretRow = malformed((m) => (extensionRow(m).secret = CANARY));
    const secretResult = parseExtensionReadModel(secretRow);
    expect(secretResult).toEqual(invalid);
    expect(JSON.stringify(secretResult)).not.toContain(CANARY);
    const advisorySecret = malformed((m) => (advisoryRow(m).value = CANARY));
    expect(parseExtensionReadModel(advisorySecret)).toEqual(invalid);
    // A valid payload never carries an instruction-body or secret-shaped key.
    const parsed = parseExtensionReadModel(validModel());
    expect(parsed.ok).toBe(true);
    expect(JSON.stringify(parsed)).not.toContain('instruction_body');
    expect(JSON.stringify(parsed)).not.toContain('secret');
  });

  it('derives the activation summary with fixed precedence and the effective trust class', () => {
    expect(activationSummaryFor([])).toBe('none');
    expect(
      activationSummaryFor([{ scope_kind: 'project', scope_id: 'p', state: 'deactivated' }]),
    ).toBe('deactivated');
    expect(
      activationSummaryFor([
        { scope_kind: 'project', scope_id: 'p', state: 'deactivated' },
        { scope_kind: 'task', scope_id: 't', state: 'active' },
      ]),
    ).toBe('active');
    expect(
      activationSummaryFor([
        { scope_kind: 'project', scope_id: 'p', state: 'active' },
        { scope_kind: 'task', scope_id: 't', state: 'revoked' },
      ]),
    ).toBe('revoked');

    const parsed = parseExtensionReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const view = buildExtensionView(parsed.value);
    expect(view.extensionCount).toBe(2);
    expect(view.advisoryCount).toBe(2);
    expect(view.extensions.map((row) => row.id)).toEqual([
      'plugin-cache-warmer',
      'skill-diff-reviewer',
    ]);
    const quarantined = view.extensions[0]!;
    expect(quarantined.typeLabel).toBe('Plugin');
    expect(quarantined.originLabel).toBe('Archive');
    expect(quarantined.installStateLabel).toBe('Installed (disabled)');
    expect(quarantined.installScopeLabel).toBe('Project');
    expect(quarantined.activationSummary).toBe('revoked');
    expect(quarantined.activationSummaryLabel).toBe('Revoked');
    expect(quarantined.activationSummaryIcon).toBe('ph-prohibit');
    expect(quarantined.activations.map((row) => row.scopeKind)).toEqual(['project', 'task']);
    expect(quarantined.activations[0]!.stateLabel).toBe('Revoked');
    expect(quarantined.activations[1]!.stateLabel).toBe('Active');
    expect(quarantined.permissionReviewLabel).toBe('Reviewed');
    expect(quarantined.permissionCount).toBe(3);
    expect(quarantined.permissionKindCounts).toEqual([
      { kind: 'file_read', kindLabel: 'File read', count: 1 },
      { kind: 'network', kindLabel: 'Network', count: 2 },
    ]);
    expect(quarantined.provenance?.trustClassLabel).toBe('Verified');
    expect(quarantined.provenance?.effectiveTrustClass).toBe('quarantined');
    expect(quarantined.provenance?.effectiveTrustClassLabel).toBe('Quarantined');
    expect(quarantined.provenance?.effectiveTrustForced).toBe(true);
    expect(quarantined.provenance?.sourceKindLabel).toBe('Registry');
    expect(quarantined.provenance?.publisher).toBe('publisher-one');
    expect(quarantined.provenance?.signers).toEqual(['signer-a', 'signer-b']);
    expect(quarantined.provenance?.license).toBe('Apache-2.0');
    expect(quarantined.provenance?.integrityDigestPresent).toBe(true);
    expect(quarantined.revocationMatched).toBe(true);
    expect(quarantined.advisories.map((row) => row.id)).toEqual(['revocation-001']);
    expect(quarantined.advisories[0]!.kindLabel).toBe('Revocation');
    expect(quarantined.advisories[0]!.severityLabel).toBe('Critical');
    expect(quarantined.compatibilityLabels.map((row) => row.label)).toEqual([
      'Fully compatible',
      'Adapted',
    ]);

    const modified = view.extensions[1]!;
    expect(modified.typeLabel).toBe('Skill');
    expect(modified.activationSummary).toBe('active');
    expect(modified.permissionReviewLabel).toBe('Reviewed');
    expect(modified.provenance?.trustClassLabel).toBe('Modified');
    expect(modified.provenance?.effectiveTrustClass).toBe('modified');
    expect(modified.provenance?.effectiveTrustForced).toBe(false);
    expect(modified.provenance?.localEdited).toBe(true);
    expect(modified.provenance?.integrityDigestPresent).toBe(false);
    expect(modified.revocationMatched).toBe(false);
    expect(modified.advisories.map((row) => row.id)).toEqual(['advisory-001']);
    expect(modified.advisories[0]!.kindLabel).toBe('Advisory');
    expect(modified.advisories[0]!.severityLabel).toBe('Medium');
    expect(modified.compatibilityLabels).toEqual([]);

    expect(view.advisories.map((row) => row.target)).toEqual([
      'skill-diff-reviewer@1.2.0',
      'plugin-cache-warmer@0.3.0',
    ]);

    // A matching advisory alone never forces quarantined; a version mismatch never matches.
    const advisoryOnly = validModel();
    advisoryOnly.advisories = [advisoryOnly.advisories[1]!];
    advisoryOnly.advisories[0] = {
      ...advisoryOnly.advisories[0]!,
      kind: 'advisory',
      extension_id: 'plugin-cache-warmer',
      version: '0.3.0',
    };
    const advisoryParsed = parseExtensionReadModel(advisoryOnly);
    expect(advisoryParsed.ok).toBe(true);
    if (advisoryParsed.ok) {
      const advisoryView = buildExtensionView(advisoryParsed.value);
      expect(advisoryView.extensions[0]!.revocationMatched).toBe(false);
      expect(advisoryView.extensions[0]!.provenance?.effectiveTrustClass).toBe('verified');
      expect(advisoryView.extensions[1]!.advisories).toEqual([]);
    }

    const uninstalledAdvisory = validModel();
    uninstalledAdvisory.advisories.splice(1, 0, {
      advisory_id: 'advisory-002',
      extension_id: 'not-installed',
      version: '1.0.0',
      kind: 'revocation',
      severity: 'low',
      reason: 'uninstalled-target',
      issuer: 'tidepool-security',
    });
    const uninstalledParsed = parseExtensionReadModel(uninstalledAdvisory);
    expect(uninstalledParsed.ok).toBe(true);
    if (uninstalledParsed.ok) {
      const uninstalledView = buildExtensionView(uninstalledParsed.value);
      expect(uninstalledView.advisoryCount).toBe(3);
      expect(uninstalledView.extensions[0]!.revocationMatched).toBe(true);
      expect(uninstalledView.extensions[1]!.revocationMatched).toBe(false);
      expect(uninstalledView.advisories.map((row) => row.id)).toEqual([
        'advisory-001',
        'advisory-002',
        'revocation-001',
      ]);
    }

    const emptyModel = validModel();
    emptyModel.extensions = [];
    emptyModel.advisories = [];
    const emptyParsed = parseExtensionReadModel(emptyModel);
    expect(emptyParsed.ok).toBe(true);
    if (emptyParsed.ok) {
      const emptyView = buildExtensionView(emptyParsed.value);
      expect(emptyView.extensionCount).toBe(0);
      expect(emptyView.advisoryCount).toBe(0);
      expect(emptyView.extensions).toEqual([]);
      expect(emptyView.advisories).toEqual([]);
    }
  });
});
