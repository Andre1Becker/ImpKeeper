import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  KNOWLEDGE_EXCLUSION_REASON_LABELS,
  KNOWLEDGE_EXCLUSION_REASON_ORDER,
  KNOWLEDGE_FLAG_LABELS,
  KNOWLEDGE_FLAG_ORDER,
  KNOWLEDGE_FRESHNESS_LABELS,
  KNOWLEDGE_FRESHNESS_ORDER,
  KNOWLEDGE_LAYER_LABELS,
  KNOWLEDGE_LAYER_ORDER,
  KNOWLEDGE_MAX_EXCLUSIONS,
  KNOWLEDGE_MAX_REPETITIONS,
  KNOWLEDGE_MAX_SOURCES,
  KNOWLEDGE_MAX_SCOPES,
  KNOWLEDGE_MEMORY_KIND_LABELS,
  KNOWLEDGE_MEMORY_KIND_ORDER,
  KNOWLEDGE_ORIGIN_LABELS,
  KNOWLEDGE_ORIGIN_ORDER,
  KNOWLEDGE_PAYLOAD_INVALID,
  KNOWLEDGE_RETENTION_LABELS,
  KNOWLEDGE_RETENTION_ORDER,
  KNOWLEDGE_SENSITIVITY_LABELS,
  KNOWLEDGE_SENSITIVITY_ORDER,
  KNOWLEDGE_SOURCE_PATH_MAX_CHARS,
  KNOWLEDGE_EXCLUSION_PATH_MAX_CHARS,
  KNOWLEDGE_TEXT_MAX_CHARS,
  KNOWLEDGE_TOKEN_MAX_CHARS,
  KNOWLEDGE_TITLE_MAX_CHARS,
  KNOWLEDGE_VERIFICATION_LABELS,
  KNOWLEDGE_VERIFICATION_ORDER,
  KNOWLEDGE_VIEW_CONTRACT_VERSION,
  PREFERENCE_ACTION_LABELS,
  PREFERENCE_ACTION_ORDER,
  PREFERENCE_CHOICES,
  PREFERENCE_DEFAULT_ACTION,
  PREFERENCE_STATUS_LABELS,
  PREFERENCE_STATUS_ORDER,
  buildKnowledgeView,
  knowledgeDeletionText,
  parseKnowledgeReadModel,
  type KnowledgeReadModel,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const modelSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-knowledge/src/model.rs'),
  'utf8',
);
const indexSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-knowledge/src/index.rs'),
  'utf8',
);
const storageSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-storage/src/knowledge.rs'),
  'utf8',
);

function rustConst(source: string, name: string): string {
  const match = new RegExp(`pub const ${name}: [a-z0-9]+ = ([\\d_]+);`).exec(source);
  if (!match) {
    throw new Error(`missing Rust constant ${name}`);
  }
  return match[1]!.replace(/_/g, '');
}

function rustOrder(source: string, name: string): string[] {
  const match = new RegExp(
    `pub const ${name}: \\[[A-Za-z]+; \\d+\\]\\s*=\\s*\\[([\\s\\S]*?)\\];`,
  ).exec(source);
  if (!match) {
    throw new Error(`missing Rust order ${name}`);
  }
  return [...match[1]!.matchAll(/::([A-Za-z0-9]+)/g)].map((entry) =>
    entry[1]!.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase(),
  );
}

function matchArms(source: string, marker: string): string[] {
  const start = source.indexOf(marker);
  if (start === -1) {
    throw new Error(`missing Rust block ${marker}`);
  }
  const end = source.indexOf('impl ', start + marker.length);
  const section = source.slice(start, end === -1 ? undefined : end);
  return [...section.matchAll(/Self::\w+ => "([a-z_]+)"/g)].map((match) => match[1]!);
}

function validModel(): KnowledgeReadModel {
  return {
    schema_version: 1,
    project_id: 'project-test',
    freshness: { status: 'stale', checked_at: 1_768_000_540 },
    active_scope: { branch: 'main', worktree: 'default' },
    scopes: [
      {
        branch: 'feature/tide',
        worktree: 'default',
        revision: 'rev-a',
        updated_at: 1_768_000_100,
        entry_count: 2,
        file_count: 2,
        symbol_count: 0,
        exclusion_count: 1,
      },
      {
        branch: 'main',
        worktree: 'default',
        revision: 'rev-b',
        updated_at: 1_768_000_200,
        entry_count: 6,
        file_count: 3,
        symbol_count: 3,
        exclusion_count: 2,
      },
    ],
    entries: [
      {
        knowledge_id: 'kn-a',
        layer: 'project_knowledge',
        scope_id: 'project:project-test',
        origin: 'explicit',
        memory_kind: 'fact',
        title: 'Cache lifetime',
        verification: 'verified',
        confidence_percent: 90,
        sensitivity: 'internal',
        retention: 'project',
        revision: 2,
        sources: [{ path: 'src/config.js', revision: 'rev-b' }],
        flags: ['conflict'],
        quarantined: false,
        user_authored: true,
      },
      {
        knowledge_id: 'kn-b',
        layer: 'global_memory',
        scope_id: 'project:project-test',
        origin: 'inferred',
        memory_kind: 'fact',
        title: 'Misplaced row',
        verification: 'contradicted',
        confidence_percent: 30,
        sensitivity: 'restricted',
        retention: 'persistent',
        revision: 1,
        sources: [],
        flags: ['unresolved_contradiction'],
        quarantined: true,
        user_authored: false,
      },
    ],
    preferences: [
      {
        preference_id: 'pref-a',
        origin: 'explicit',
        explicit: true,
        text: 'Prefer tide readings in UTC.',
        repetitions: 3,
        status: 'pending_global_promotion',
      },
      {
        preference_id: 'pref-b',
        origin: 'inferred',
        explicit: false,
        text: 'Run tests first.',
        repetitions: 1,
        status: 'saved_for_project',
      },
    ],
    exclusions: [
      { path: '.env', reason: 'sensitive' },
      { path: 'dist/', reason: 'generated' },
    ],
  };
}

function malformed(mutate: (model: Record<string, unknown>) => void): unknown {
  const model = structuredClone(validModel()) as unknown as Record<string, unknown>;
  mutate(model);
  return model;
}

const invalid = { ok: false, label: KNOWLEDGE_PAYLOAD_INVALID };

describe('WP08/WP12 knowledge read-model contract binding', () => {
  it('matches the WP08 Rust vocabulary, fixed orders and bounds', () => {
    expect(KNOWLEDGE_VIEW_CONTRACT_VERSION).toBe(1);
    expect(KNOWLEDGE_PAYLOAD_INVALID).toBe('interface_knowledge_payload');

    expect([...KNOWLEDGE_LAYER_ORDER]).toEqual(rustOrder(modelSource, 'KNOWLEDGE_LAYER_ORDER'));
    expect(KNOWLEDGE_LAYER_ORDER).toHaveLength(6);
    expect([...KNOWLEDGE_FLAG_ORDER]).toEqual(rustOrder(modelSource, 'KNOWLEDGE_FLAG_ORDER'));
    expect(KNOWLEDGE_FLAG_ORDER).toHaveLength(6);
    expect([...KNOWLEDGE_ORIGIN_ORDER]).toEqual(rustOrder(modelSource, 'KNOWLEDGE_ORIGIN_ORDER'));
    expect([...KNOWLEDGE_VERIFICATION_ORDER]).toEqual(
      rustOrder(modelSource, 'VERIFICATION_STATUS_ORDER'),
    );
    expect([...KNOWLEDGE_SENSITIVITY_ORDER]).toEqual(rustOrder(modelSource, 'SENSITIVITY_ORDER'));
    expect([...KNOWLEDGE_RETENTION_ORDER]).toEqual(rustOrder(modelSource, 'RETENTION_CLASS_ORDER'));
    expect([...KNOWLEDGE_MEMORY_KIND_ORDER]).toEqual(rustOrder(modelSource, 'MEMORY_KIND_ORDER'));
    expect([...PREFERENCE_ACTION_ORDER]).toEqual(rustOrder(modelSource, 'PREFERENCE_ACTION_ORDER'));
    expect(PREFERENCE_ACTION_ORDER).toEqual(matchArms(modelSource, 'impl PreferenceAction'));
    expect([...KNOWLEDGE_EXCLUSION_REASON_ORDER]).toEqual(
      matchArms(indexSource, 'impl ExclusionReason'),
    );
    // Every fixed list is also bound through the `as_str` match arms of the WP08 enums.
    expect(matchArms(modelSource, 'impl KnowledgeLayer')).toEqual([...KNOWLEDGE_LAYER_ORDER]);
    expect(matchArms(modelSource, 'impl KnowledgeOrigin')).toEqual([...KNOWLEDGE_ORIGIN_ORDER]);
    expect(matchArms(modelSource, 'impl VerificationStatus')).toEqual([
      ...KNOWLEDGE_VERIFICATION_ORDER,
    ]);
    expect(matchArms(modelSource, 'impl Sensitivity')).toEqual([...KNOWLEDGE_SENSITIVITY_ORDER]);
    expect(matchArms(modelSource, 'impl RetentionClass')).toEqual([...KNOWLEDGE_RETENTION_ORDER]);
    expect(matchArms(modelSource, 'impl MemoryKind')).toEqual([...KNOWLEDGE_MEMORY_KIND_ORDER]);
    expect(matchArms(modelSource, 'impl KnowledgeFlag')).toEqual([...KNOWLEDGE_FLAG_ORDER]);
    // Ignore is the default WP08 preference action, parsed from the Rust source.
    const defaultArm = /default_action: PreferenceAction::([A-Za-z]+)/.exec(modelSource);
    expect(defaultArm).not.toBeNull();
    const defaultAction = defaultArm![1]!.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase();
    expect(defaultAction).toBe(PREFERENCE_DEFAULT_ACTION);
    for (const status of PREFERENCE_STATUS_ORDER) {
      expect(storageSource).toContain(`"${status}"`);
    }
    expect(KNOWLEDGE_FRESHNESS_ORDER).toEqual(['fresh', 'stale', 'index_missing']);
    expect(storageSource).toContain('status: "index_missing"');
    expect(storageSource).toContain('status: if fresh { "fresh" } else { "stale" }');

    expect(rustConst(modelSource, 'MAX_KNOWLEDGE_TOKEN_CHARS')).toBe(
      String(KNOWLEDGE_TOKEN_MAX_CHARS),
    );
    expect(rustConst(modelSource, 'MAX_KNOWLEDGE_TITLE_CHARS')).toBe(
      String(KNOWLEDGE_TITLE_MAX_CHARS),
    );
    expect(rustConst(modelSource, 'MAX_KNOWLEDGE_CONTENT_BYTES')).toBe(
      String(KNOWLEDGE_TEXT_MAX_CHARS),
    );
    expect(rustConst(modelSource, 'MAX_KNOWLEDGE_SOURCE_PATH_CHARS')).toBe(
      String(KNOWLEDGE_SOURCE_PATH_MAX_CHARS),
    );
    expect(rustConst(indexSource, 'MAX_INDEX_PATH_CHARS')).toBe(
      String(KNOWLEDGE_EXCLUSION_PATH_MAX_CHARS),
    );
    expect(rustConst(indexSource, 'MAX_INDEX_EXCLUSIONS')).toBe(String(KNOWLEDGE_MAX_EXCLUSIONS));
    expect(rustConst(modelSource, 'MAX_KNOWLEDGE_SOURCE_REVISION_CHARS')).toBe(
      String(KNOWLEDGE_TOKEN_MAX_CHARS),
    );
    expect(rustConst(modelSource, 'MAX_KNOWLEDGE_SOURCES')).toBe(String(KNOWLEDGE_MAX_SOURCES));
    expect(rustConst(modelSource, 'MAX_KNOWLEDGE_REPETITIONS')).toBe(
      String(KNOWLEDGE_MAX_REPETITIONS),
    );
    expect(rustConst(storageSource, 'MAX_INDEX_SCOPES')).toBe(String(KNOWLEDGE_MAX_SCOPES));

    expect([...PREFERENCE_STATUS_ORDER]).toEqual([
      'ignored',
      'saved_for_project',
      'pending_global_promotion',
      'saved_globally',
      'declined',
    ]);
    expect(Object.keys(KNOWLEDGE_LAYER_LABELS)).toEqual([...KNOWLEDGE_LAYER_ORDER]);
    expect(Object.keys(KNOWLEDGE_FLAG_LABELS)).toEqual([...KNOWLEDGE_FLAG_ORDER]);
    expect(Object.keys(KNOWLEDGE_ORIGIN_LABELS)).toEqual([...KNOWLEDGE_ORIGIN_ORDER]);
    expect(Object.keys(KNOWLEDGE_VERIFICATION_LABELS)).toEqual([...KNOWLEDGE_VERIFICATION_ORDER]);
    expect(Object.keys(KNOWLEDGE_SENSITIVITY_LABELS)).toEqual([...KNOWLEDGE_SENSITIVITY_ORDER]);
    expect(Object.keys(KNOWLEDGE_RETENTION_LABELS)).toEqual([...KNOWLEDGE_RETENTION_ORDER]);
    expect(Object.keys(KNOWLEDGE_MEMORY_KIND_LABELS)).toEqual([...KNOWLEDGE_MEMORY_KIND_ORDER]);
    expect(Object.keys(KNOWLEDGE_EXCLUSION_REASON_LABELS)).toEqual([
      ...KNOWLEDGE_EXCLUSION_REASON_ORDER,
    ]);
    expect(Object.keys(KNOWLEDGE_FRESHNESS_LABELS)).toEqual([...KNOWLEDGE_FRESHNESS_ORDER]);
    expect(Object.keys(PREFERENCE_ACTION_LABELS)).toEqual([...PREFERENCE_ACTION_ORDER]);
    expect(Object.keys(PREFERENCE_STATUS_LABELS)).toEqual([...PREFERENCE_STATUS_ORDER]);
  });

  it('parses a valid read model and preserves fixed orders', () => {
    const parsed = parseKnowledgeReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.schema_version).toBe(1);
      expect(parsed.value.active_scope).toEqual({ branch: 'main', worktree: 'default' });
      expect(parsed.value.scopes.map((scope) => scope.branch)).toEqual(['feature/tide', 'main']);
    }
    const missingIndex = validModel();
    missingIndex.freshness = { status: 'index_missing', checked_at: 1 };
    missingIndex.active_scope = null;
    missingIndex.scopes = [];
    missingIndex.exclusions = [];
    expect(parseKnowledgeReadModel(missingIndex).ok).toBe(true);
  });

  it('rejects malformed top-level, freshness, scope and exclusion payloads', () => {
    expect(parseKnowledgeReadModel(null)).toEqual(invalid);
    expect(parseKnowledgeReadModel([])).toEqual(invalid);
    expect(parseKnowledgeReadModel({})).toEqual(invalid);
    expect(parseKnowledgeReadModel(malformed((m) => (m.extra = true)))).toEqual(invalid);
    expect(parseKnowledgeReadModel(malformed((m) => (m.schema_version = 2)))).toEqual(invalid);
    expect(parseKnowledgeReadModel(malformed((m) => (m.project_id = 'global')))).toEqual(invalid);
    expect(parseKnowledgeReadModel(malformed((m) => (m.project_id = 'bad id')))).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => ((m.freshness as Record<string, unknown>).status = 'old')),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => ((m.freshness as Record<string, unknown>).checked_at = -1)),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => ((m.freshness as Record<string, unknown>).extra = 1)),
      ),
    ).toEqual(invalid);
    // index_missing requires no active scope, scopes or exclusions.
    expect(
      parseKnowledgeReadModel(
        malformed((m) => ((m.freshness as Record<string, unknown>).status = 'index_missing')),
      ),
    ).toEqual(invalid);
    // fresh/stale require an active scope that exists in the scope rows.
    expect(parseKnowledgeReadModel(malformed((m) => (m.active_scope = null)))).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => (m.active_scope = { branch: 'other', worktree: 'default' })),
      ),
    ).toEqual(invalid);
    expect(parseKnowledgeReadModel(malformed((m) => (m.scopes = [])))).toEqual(invalid);
    // Scope rows must be sorted by branch then worktree and unique.
    expect(
      parseKnowledgeReadModel(
        malformed((m) => {
          const scopes = m.scopes as KnowledgeReadModel['scopes'];
          m.scopes = [scopes[1]!, scopes[0]!];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => {
          const scopes = m.scopes as KnowledgeReadModel['scopes'];
          m.scopes = [scopes[1]!, { ...scopes[1]! }];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => {
          const scopes = m.scopes as KnowledgeReadModel['scopes'];
          scopes[1]!.symbol_count = 7;
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => {
          m.scopes = Array.from({ length: KNOWLEDGE_MAX_SCOPES + 1 }, (_, index) => ({
            branch: `branch-${String(index).padStart(3, '0')}`,
            worktree: 'default',
            revision: 'rev',
            updated_at: 1,
            entry_count: 0,
            file_count: 0,
            symbol_count: 0,
            exclusion_count: 0,
          }));
        }),
      ),
    ).toEqual(invalid);
    // Exclusions must be sorted by path with known reasons.
    expect(
      parseKnowledgeReadModel(
        malformed((m) => {
          const exclusions = m.exclusions as KnowledgeReadModel['exclusions'];
          m.exclusions = [exclusions[1]!, exclusions[0]!];
        }),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => ((m.exclusions as Array<Record<string, unknown>>)[0]!.reason = 'other')),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed(
          (m) => ((m.exclusions as Array<Record<string, unknown>>)[0]!.path = '/etc/passwd'),
        ),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => ((m.exclusions as Array<Record<string, unknown>>)[0]!.path = 'a/../b')),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => ((m.exclusions as Array<Record<string, unknown>>)[0]!.path = './a')),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => ((m.exclusions as Array<Record<string, unknown>>)[0]!.path = 'a\\b')),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed(
          (m) => ((m.exclusions as Array<Record<string, unknown>>)[0]!.path = '.env\u0085'),
        ),
      ),
    ).toEqual(invalid);
    const prefix = validModel();
    prefix.exclusions = [{ path: 'secrets/', reason: 'sensitive' }];
    expect(parseKnowledgeReadModel(prefix).ok).toBe(true);
    const astralExclusion = validModel();
    astralExclusion.exclusions = [{ path: `${'\u{1f600}'.repeat(256)}/`, reason: 'explicit' }];
    expect(parseKnowledgeReadModel(astralExclusion).ok).toBe(true);
    const overlongExclusion = validModel();
    overlongExclusion.exclusions = [{ path: `${'\u{1f600}'.repeat(257)}/`, reason: 'explicit' }];
    expect(parseKnowledgeReadModel(overlongExclusion)).toEqual(invalid);
    // WP08 index reference tokens allow '@' (branch/worktree/revision).
    const atRef = validModel();
    atRef.scopes = [atRef.scopes[1]!];
    atRef.scopes[0]!.branch = 'release@1';
    atRef.active_scope = { branch: 'release@1', worktree: 'default' };
    expect(parseKnowledgeReadModel(atRef).ok).toBe(true);
    // checked_at and updated_at stay inside the JS Date displayable range.
    expect(
      parseKnowledgeReadModel(
        malformed((m) => ((m.freshness as Record<string, unknown>).checked_at = 8_640_000_000_001)),
      ),
    ).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => {
          (m.scopes as Array<Record<string, unknown>>)[0]!.updated_at = 8_640_000_000_001;
        }),
      ),
    ).toEqual(invalid);
  });

  it('rejects malformed entries, flag order and lifecycle rules', () => {
    const entryMutation = (mutate: (entry: Record<string, unknown>) => void) =>
      parseKnowledgeReadModel(
        malformed((m) => {
          const entries = m.entries as Array<Record<string, unknown>>;
          mutate(entries[0]!);
        }),
      );
    expect(entryMutation((e) => (e.extra = 1))).toEqual(invalid);
    expect(entryMutation((e) => (e.knowledge_id = ''))).toEqual(invalid);
    expect(entryMutation((e) => (e.layer = 'future_layer'))).toEqual(invalid);
    expect(entryMutation((e) => (e.memory_kind = 'future_kind'))).toEqual(invalid);
    expect(entryMutation((e) => (e.confidence_percent = 101))).toEqual(invalid);
    expect(entryMutation((e) => (e.revision = 0))).toEqual(invalid);
    expect(entryMutation((e) => (e.title = 'bad\u0000title'))).toEqual(invalid);
    expect(entryMutation((e) => (e.title = 'Title\u0085with C1'))).toEqual(invalid);
    expect(entryMutation((e) => (e.title = '   '))).toEqual(invalid);
    expect(entryMutation((e) => (e.title = '\u{1f600}'.repeat(129)))).toEqual(invalid);
    expect(entryMutation((e) => (e.title = '\u{1f600}'.repeat(128))).ok).toBe(true);
    expect(entryMutation((e) => (e.title = 'x'.repeat(KNOWLEDGE_TITLE_MAX_CHARS + 1)))).toEqual(
      invalid,
    );
    expect(entryMutation((e) => (e.flags = ['conflict', 'duplicate']))).toEqual(invalid);
    expect(entryMutation((e) => (e.flags = ['duplicate', 'duplicate']))).toEqual(invalid);
    expect(entryMutation((e) => (e.flags = ['unknown_flag']))).toEqual(invalid);
    expect(entryMutation((e) => (e.quarantined = true))).toEqual(invalid);
    expect(entryMutation((e) => (e.scope_id = 'global'))).toEqual(invalid);
    expect(
      entryMutation((e) => {
        e.sources = Array.from({ length: KNOWLEDGE_MAX_SOURCES + 1 }, () => ({
          path: 'src/a.ts',
          revision: 'rev',
        }));
      }),
    ).toEqual(invalid);
    expect(
      entryMutation((e) => ((e.sources as Array<Record<string, unknown>>)[0]!.path = '../x')),
    ).toEqual(invalid);
    expect(
      entryMutation((e) => ((e.sources as Array<Record<string, unknown>>)[0]!.path = './a')),
    ).toEqual(invalid);
    expect(
      entryMutation((e) => ((e.sources as Array<Record<string, unknown>>)[0]!.path = '/src/a.ts')),
    ).toEqual(invalid);
    expect(
      entryMutation(
        (e) =>
          ((e.sources as Array<Record<string, unknown>>)[0]!.path =
            `${'\u{1f600}'.repeat(250)}.md`),
      ),
    ).toMatchObject({ ok: true });
    expect(
      entryMutation(
        (e) =>
          ((e.sources as Array<Record<string, unknown>>)[0]!.path =
            `${'\u{1f600}'.repeat(256)}.md`),
      ),
    ).toEqual(invalid);
    expect(
      entryMutation(
        (e) => ((e.sources as Array<Record<string, unknown>>)[0]!.path = 'src\u0085.ts'),
      ),
    ).toEqual(invalid);
    expect(
      entryMutation((e) => ((e.sources as Array<Record<string, unknown>>)[0]!.revision = 'rev/x')),
    ).toEqual(invalid);
    expect(
      entryMutation((e) => ((e.sources as Array<Record<string, unknown>>)[0]!.revision = 'Rev@1')),
    ).toEqual(invalid);
    expect(entryMutation((e) => (e.verification = 'stale'))).toEqual(invalid);
    expect(entryMutation((e) => (e.flags = [])).ok).toBe(true);
    // temporary_instruction is only valid for temporary_session_context/session.
    expect(
      parseKnowledgeReadModel(
        malformed((m) => {
          const entry = (m.entries as Array<Record<string, unknown>>)[0]!;
          entry.memory_kind = 'temporary_instruction';
        }),
      ),
    ).toEqual(invalid);
    const temp = validModel();
    temp.entries[0]!.memory_kind = 'temporary_instruction';
    temp.entries[0]!.layer = 'temporary_session_context';
    temp.entries[0]!.retention = 'session';
    expect(parseKnowledgeReadModel(temp).ok).toBe(true);
    // Entries must be sorted by knowledge_id ascending and unique; an empty
    // entry list stays valid (a project without recorded knowledge entries).
    expect(
      parseKnowledgeReadModel(
        malformed((m) => {
          const entries = m.entries as KnowledgeReadModel['entries'];
          m.entries = [entries[1]!, entries[0]!];
        }),
      ),
    ).toEqual(invalid);
    expect(parseKnowledgeReadModel(malformed((m) => (m.entries = []))).ok).toBe(true);
  });

  it('rejects malformed preference rows and bounds', () => {
    const preferenceMutation = (mutate: (preference: Record<string, unknown>) => void) =>
      parseKnowledgeReadModel(
        malformed((m) => {
          const preferences = m.preferences as Array<Record<string, unknown>>;
          mutate(preferences[0]!);
        }),
      );
    expect(preferenceMutation((p) => (p.extra = 1))).toEqual(invalid);
    expect(preferenceMutation((p) => (p.status = 'approved'))).toEqual(invalid);
    expect(preferenceMutation((p) => (p.repetitions = 0))).toEqual(invalid);
    expect(preferenceMutation((p) => (p.repetitions = KNOWLEDGE_MAX_REPETITIONS + 1))).toEqual(
      invalid,
    );
    expect(preferenceMutation((p) => (p.text = ''))).toEqual(invalid);
    expect(preferenceMutation((p) => (p.text = 'x'.repeat(KNOWLEDGE_TEXT_MAX_CHARS + 1)))).toEqual(
      invalid,
    );
    expect(preferenceMutation((p) => (p.text = '   '))).toEqual(invalid);
    expect(preferenceMutation((p) => (p.text = 'Prefer\u0080control'))).toEqual(invalid);
    expect(preferenceMutation((p) => (p.text = 'Line one\nLine two\tTabbed'))).toMatchObject({
      ok: true,
    });
    // A prototype-inherited expected key with a bogus own key must fail closed.
    const base = validModel() as unknown as Record<string, unknown>;
    const { schema_version: _schemaVersion, ...rest } = base;
    const inherited = Object.assign(Object.create({ schema_version: 1 }), rest, { bogus: true });
    expect(parseKnowledgeReadModel(inherited)).toEqual(invalid);
    expect(
      preferenceMutation((p) => (p.text = '\u{1f600}'.repeat(KNOWLEDGE_TEXT_MAX_CHARS))),
    ).toMatchObject({ ok: true });
    expect(preferenceMutation((p) => (p.explicit = 'yes'))).toEqual(invalid);
    expect(
      parseKnowledgeReadModel(
        malformed((m) => {
          const preferences = m.preferences as KnowledgeReadModel['preferences'];
          m.preferences = [preferences[1]!, preferences[0]!];
        }),
      ),
    ).toEqual(invalid);
  });
});

describe('knowledge read-only view model', () => {
  it('builds one view with fixed layers, labels, deletion boundary and preferences', () => {
    const model = validModel();
    const view = buildKnowledgeView(model);
    expect(view.freshnessStatus).toBe('stale');
    expect(view.freshnessLabel).toBe('Stale');
    expect(view.checkedAt).toBe(1_768_000_540);
    expect(view.activeScopeText).toBe('main · default');
    expect(view.scopeRows.map((row) => `${row.branch}/${row.worktree}`)).toEqual([
      'feature/tide/default',
      'main/default',
    ]);
    expect(view.scopeRows[1]!.countsText).toBe('entries 6 · files 3 · symbols 3 · exclusions 2');
    expect(view.layers.map((group) => group.layer)).toEqual([...KNOWLEDGE_LAYER_ORDER]);
    const filled = view.layers.filter((group) => group.entries.length > 0);
    expect(filled.map((group) => group.layer)).toEqual(['global_memory', 'project_knowledge']);
    expect(
      view.layers.find((group) => group.layer === 'project_knowledge')!.entries[0]!.flags,
    ).toEqual([{ flag: 'conflict', label: 'Conflict', icon: 'ph-warning' }]);
    expect(view.quarantinedCount).toBe(1);
    expect(view.entryCount).toBe(2);
    expect(view.pendingPreferences).toHaveLength(1);
    expect(view.pendingPreferences[0]!.text).toBe('Prefer tide readings in UTC.');
    expect(view.pendingPreferences[0]!.choices).toEqual([
      { action: 'save_globally', label: 'Save globally', isDefault: false },
      { action: 'save_for_project', label: 'Save for this project', isDefault: false },
      { action: 'ignore', label: 'Ignore', isDefault: true },
    ]);
    expect(view.pendingPreferences[0]!.choices).toEqual([...PREFERENCE_CHOICES]);
    expect(view.preferenceCount).toBe(2);
    expect(view.exclusions).toEqual([
      { path: '.env', reasonLabel: 'Sensitive' },
      { path: 'dist/', reasonLabel: 'Generated' },
    ]);
    expect(view.exclusionCount).toBe(2);
    expect(
      view.layers.find((group) => group.layer === 'project_knowledge')!.entries[0]!.deletionText,
    ).toBe('Deletion requires explicit owner authorization');
    expect(
      view.layers.find((group) => group.layer === 'global_memory')!.entries[0]!.deletionText,
    ).toBe('Derived entry · deletion does not require explicit owner authorization');
    expect(knowledgeDeletionText(true)).toBe('Deletion requires explicit owner authorization');
  });

  it('renders an explicit empty state for index_missing without guessing scopes', () => {
    const model = validModel();
    model.freshness = { status: 'index_missing', checked_at: 10 };
    model.active_scope = null;
    model.scopes = [];
    model.exclusions = [];
    model.preferences = [];
    model.entries = [];
    const parsed = parseKnowledgeReadModel(model);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      const view = buildKnowledgeView(parsed.value);
      expect(view.freshnessLabel).toBe('Index missing');
      expect(view.activeScopeText).toBe('No indexed scope');
      expect(view.scopeRows).toEqual([]);
      expect(view.entryCount).toBe(0);
      expect(view.pendingPreferences).toEqual([]);
      expect(view.exclusions).toEqual([]);
      expect(view.layers.every((group) => group.entries.length === 0)).toBe(true);
    }
  });
});
