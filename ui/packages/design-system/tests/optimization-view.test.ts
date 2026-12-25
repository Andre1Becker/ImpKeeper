import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  OPTIMIZATION_ACTOR_MAX_CHARS,
  OPTIMIZATION_APPROVAL_STATE_ICONS,
  OPTIMIZATION_APPROVAL_STATE_LABELS,
  OPTIMIZATION_APPROVAL_STATE_ORDER,
  OPTIMIZATION_CHECK_OUTCOME_ICONS,
  OPTIMIZATION_CHECK_OUTCOME_LABELS,
  OPTIMIZATION_CHECK_OUTCOME_ORDER,
  OPTIMIZATION_DEFAULT_MODE,
  OPTIMIZATION_EVIDENCE_ICONS,
  OPTIMIZATION_EVIDENCE_LABELS,
  OPTIMIZATION_EVIDENCE_LABEL_ORDER,
  OPTIMIZATION_MAX_HISTORY,
  OPTIMIZATION_MAX_PROPOSALS,
  OPTIMIZATION_MAX_REGRESSION_CHECKS,
  OPTIMIZATION_MODE_ICONS,
  OPTIMIZATION_MODE_LABELS,
  OPTIMIZATION_MODE_ORDER,
  OPTIMIZATION_PAYLOAD_INVALID,
  OPTIMIZATION_PROPOSAL_ID_MAX_CHARS,
  OPTIMIZATION_PROJECT_TOKEN_MAX_CHARS,
  OPTIMIZATION_REVISION_MAX,
  OPTIMIZATION_RISK_ICONS,
  OPTIMIZATION_RISK_LABELS,
  OPTIMIZATION_RISK_ORDER,
  OPTIMIZATION_STATUS_ICONS,
  OPTIMIZATION_STATUS_LABELS,
  OPTIMIZATION_STATUS_ORDER,
  OPTIMIZATION_TARGET_ICONS,
  OPTIMIZATION_TARGET_LABELS,
  OPTIMIZATION_TARGET_ORDER,
  OPTIMIZATION_TEXT_MAX_CHARS,
  OPTIMIZATION_UNIT_LABELS,
  OPTIMIZATION_UNIT_ORDER,
  OPTIMIZATION_UNIX_SECONDS_MAX,
  OPTIMIZATION_VALUE_MAX,
  OPTIMIZATION_VIEW_CONTRACT_VERSION,
  buildOptimizationView,
  optimizationValueText,
  parseOptimizationReadModel,
  type OptimizationProposal,
  type OptimizationReadModel,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const quotaSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-core/src/quota.rs'),
  'utf8',
);

function quotaEnumArms(source: string, name: string): string[] {
  const marker = `quota_enum!(${name} {`;
  const start = source.indexOf(marker);
  if (start === -1) {
    throw new Error(`missing Rust enum ${name}`);
  }
  const end = source.indexOf('})', start);
  const section = source.slice(start, end === -1 ? undefined : end);
  return [...section.matchAll(/[A-Za-z0-9]+ => "([a-z_]+)"/g)].map((entry) => entry[1]!);
}

const CANARY = 'canary-optimization-content-secret-5a7c';

function validProposalA(): OptimizationProposal {
  return {
    proposal_id: 'proposal-a',
    objective: 'Remove duplicated project instructions.',
    scope: 'Project instruction file',
    target: 'instructions',
    status: 'adopted',
    revision: 2,
    risk: 'low',
    reversible: true,
    evidence_label: 'measured',
    baseline: { label: 'measured', value: 100, unit: 'count' },
    expected_benefit: { label: 'estimated', value: 20, unit: 'percent' },
    measured_benefit: { label: 'calculated', value: 18, unit: 'percent' },
    overhead: { label: 'calculated', value: 500, unit: 'tokens' },
    regression_checks: [
      { id: 'check-a', outcome: 'passed' },
      { id: 'check-b', outcome: 'failed' },
    ],
    approval: { state: 'approved', actor: 'owner' },
    rollback_plan: 'Restore the previous project instruction set.',
    rollback_available: true,
    updated_at: 1_767_996_400,
    history: [
      { revision: 1, status: 'proposed', recorded_at: 1_767_910_000 },
      { revision: 2, status: 'adopted', recorded_at: 1_767_996_400 },
    ],
  };
}

function validProposalB(): OptimizationProposal {
  return {
    proposal_id: 'proposal-b',
    objective: 'Refresh the project skill draft.',
    scope: 'Project-owned skill draft',
    target: 'skills',
    status: 'proposed',
    revision: 1,
    risk: 'medium',
    reversible: false,
    evidence_label: 'provider_reported',
    baseline: { label: 'provider_reported', value: 2_000, unit: 'tokens' },
    expected_benefit: { label: 'unknown', value: null, unit: 'tokens' },
    measured_benefit: { label: 'unknown', value: null, unit: 'percent' },
    overhead: { label: 'estimated', value: 100, unit: 'tokens' },
    regression_checks: [],
    approval: { state: 'pending', actor: null },
    rollback_plan: 'Revert the skill draft to the imported original.',
    rollback_available: false,
    updated_at: 1_767_992_800,
    history: [],
  };
}

function validModel(): OptimizationReadModel {
  return {
    schema_version: 1,
    project_id: 'project-test',
    captured_at: 1_768_004_000,
    mode: 'suggest',
    proposals: [validProposalA(), validProposalB()],
    proposals_truncated: false,
  };
}

const FAIL = { ok: false as const, label: OPTIMIZATION_PAYLOAD_INVALID };

function mutateModel(mutator: (model: Record<string, unknown>) => void): unknown {
  const model = validModel() as unknown as Record<string, unknown>;
  mutator(model);
  return model;
}

function mutateProposal(
  mutator: (model: Record<string, unknown>, proposal: Record<string, unknown>) => void,
): unknown {
  return mutateModel((model) => {
    const proposals = model.proposals as Record<string, unknown>[];
    mutator(model, proposals[0]!);
  });
}

describe('optimization view contract binding', () => {
  it('binds the five evidence labels to the WP10 TelemetryLabel enum', () => {
    const labels = quotaEnumArms(quotaSource, 'TelemetryLabel');
    expect(labels).toEqual(['measured', 'provider_reported', 'calculated', 'estimated', 'unknown']);
    expect([...OPTIMIZATION_EVIDENCE_LABEL_ORDER]).toEqual(labels);
    expect(OPTIMIZATION_EVIDENCE_LABELS).toEqual({
      measured: 'Measured',
      provider_reported: 'Provider reported',
      calculated: 'Calculated',
      estimated: 'Estimated',
      unknown: 'Unknown',
    });
    expect(OPTIMIZATION_EVIDENCE_ICONS).toEqual({
      measured: 'ph-gauge',
      provider_reported: 'ph-broadcast',
      calculated: 'ph-arrows-clockwise',
      estimated: 'ph-hourglass',
      unknown: 'ph-question',
    });
  });

  it('records the UI-defined mode, target, status, risk, check outcome, approval and unit vocabulary', () => {
    expect([...OPTIMIZATION_MODE_ORDER]).toEqual([
      'disabled',
      'observe',
      'suggest',
      'test',
      'apply_low_risk',
      'custom',
    ]);
    expect(OPTIMIZATION_MODE_LABELS).toEqual({
      disabled: 'Disabled',
      observe: 'Observe',
      suggest: 'Suggest',
      test: 'Test',
      apply_low_risk: 'Apply low risk',
      custom: 'Custom',
    });
    expect(OPTIMIZATION_DEFAULT_MODE).toBe('suggest');
    expect(OPTIMIZATION_MODE_ICONS).toEqual({
      disabled: 'ph-pause',
      observe: 'ph-eye',
      suggest: 'ph-lightbulb',
      test: 'ph-flask',
      apply_low_risk: 'ph-shield-check',
      custom: 'ph-sliders-horizontal',
    });

    expect([...OPTIMIZATION_TARGET_ORDER]).toEqual([
      'instructions',
      'skills',
      'knowledge',
      'routing',
      'context_strategy',
      'tool_selection',
      'subagent_workflows',
    ]);
    expect(OPTIMIZATION_TARGET_LABELS).toEqual({
      instructions: 'Instructions',
      skills: 'Skills',
      knowledge: 'Knowledge',
      routing: 'Routing',
      context_strategy: 'Context strategy',
      tool_selection: 'Tool selection',
      subagent_workflows: 'Subagent workflows',
    });
    expect(OPTIMIZATION_TARGET_ICONS).toEqual({
      instructions: 'ph-file-text',
      skills: 'ph-puzzle-piece',
      knowledge: 'ph-book-open',
      routing: 'ph-signpost',
      context_strategy: 'ph-stack',
      tool_selection: 'ph-wrench',
      subagent_workflows: 'ph-tree-structure',
    });

    expect([...OPTIMIZATION_STATUS_ORDER]).toEqual([
      'proposed',
      'deferred',
      'rejected',
      'testing',
      'adopted',
      'rolled_back',
      'disabled',
    ]);
    expect(OPTIMIZATION_STATUS_LABELS).toEqual({
      proposed: 'Proposed',
      deferred: 'Deferred',
      rejected: 'Rejected',
      testing: 'Testing',
      adopted: 'Adopted',
      rolled_back: 'Rolled back',
      disabled: 'Disabled',
    });
    expect(OPTIMIZATION_STATUS_ICONS).toEqual({
      proposed: 'ph-lightbulb',
      deferred: 'ph-hourglass',
      rejected: 'ph-x-circle',
      testing: 'ph-flask',
      adopted: 'ph-check-circle',
      rolled_back: 'ph-arrow-u-up-left',
      disabled: 'ph-pause',
    });

    expect([...OPTIMIZATION_RISK_ORDER]).toEqual(['low', 'medium', 'high']);
    expect(OPTIMIZATION_RISK_LABELS).toEqual({ low: 'Low', medium: 'Medium', high: 'High' });
    expect(OPTIMIZATION_RISK_ICONS).toEqual({
      low: 'ph-shield-check',
      medium: 'ph-warning',
      high: 'ph-warning-octagon',
    });

    expect([...OPTIMIZATION_CHECK_OUTCOME_ORDER]).toEqual([
      'not_run',
      'passed',
      'failed',
      'blocked',
    ]);
    expect(OPTIMIZATION_CHECK_OUTCOME_LABELS).toEqual({
      not_run: 'Not run',
      passed: 'Passed',
      failed: 'Failed',
      blocked: 'Blocked',
    });
    expect(OPTIMIZATION_CHECK_OUTCOME_ICONS).toEqual({
      not_run: 'ph-minus-circle',
      passed: 'ph-check-circle',
      failed: 'ph-x-circle',
      blocked: 'ph-prohibit',
    });

    expect([...OPTIMIZATION_APPROVAL_STATE_ORDER]).toEqual([
      'not_required',
      'pending',
      'approved',
      'denied',
    ]);
    expect(OPTIMIZATION_APPROVAL_STATE_LABELS).toEqual({
      not_required: 'Not required',
      pending: 'Pending',
      approved: 'Approved',
      denied: 'Denied',
    });
    expect(OPTIMIZATION_APPROVAL_STATE_ICONS).toEqual({
      not_required: 'ph-minus',
      pending: 'ph-hourglass',
      approved: 'ph-check-circle',
      denied: 'ph-x-circle',
    });

    expect([...OPTIMIZATION_UNIT_ORDER]).toEqual([
      'count',
      'tokens',
      'micros',
      'seconds',
      'percent',
    ]);
    expect(OPTIMIZATION_UNIT_LABELS).toEqual({
      count: 'count',
      tokens: 'tokens',
      micros: 'micros',
      seconds: 'seconds',
      percent: 'percent',
    });

    for (const [labels, order] of [
      [OPTIMIZATION_MODE_LABELS, OPTIMIZATION_MODE_ORDER],
      [OPTIMIZATION_TARGET_LABELS, OPTIMIZATION_TARGET_ORDER],
      [OPTIMIZATION_STATUS_LABELS, OPTIMIZATION_STATUS_ORDER],
      [OPTIMIZATION_RISK_LABELS, OPTIMIZATION_RISK_ORDER],
      [OPTIMIZATION_CHECK_OUTCOME_LABELS, OPTIMIZATION_CHECK_OUTCOME_ORDER],
      [OPTIMIZATION_APPROVAL_STATE_LABELS, OPTIMIZATION_APPROVAL_STATE_ORDER],
      [OPTIMIZATION_UNIT_LABELS, OPTIMIZATION_UNIT_ORDER],
    ] as const) {
      expect(Object.keys(labels)).toEqual([...order]);
    }

    expect(OPTIMIZATION_VIEW_CONTRACT_VERSION).toBe(1);
    expect(OPTIMIZATION_PAYLOAD_INVALID).toBe('interface_optimization_payload');
    expect(OPTIMIZATION_MAX_PROPOSALS).toBe(16);
    expect(OPTIMIZATION_MAX_REGRESSION_CHECKS).toBe(8);
    expect(OPTIMIZATION_MAX_HISTORY).toBe(16);
    expect(OPTIMIZATION_PROPOSAL_ID_MAX_CHARS).toBe(64);
    expect(OPTIMIZATION_ACTOR_MAX_CHARS).toBe(128);
    expect(OPTIMIZATION_TEXT_MAX_CHARS).toBe(160);
    expect(OPTIMIZATION_PROJECT_TOKEN_MAX_CHARS).toBe(128);
    expect(OPTIMIZATION_REVISION_MAX).toBe(1_000_000);
    expect(OPTIMIZATION_VALUE_MAX).toBe(1_000_000_000_000_000);
    expect(OPTIMIZATION_UNIX_SECONDS_MAX).toBe(8_640_000_000_000);
  });
});

describe('optimization read model validation', () => {
  it('accepts the valid payload and empty proposal or history lists', () => {
    const parsed = parseOptimizationReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.project_id).toBe('project-test');
      expect(parsed.value.mode).toBe('suggest');
      expect(parsed.value.proposals).toHaveLength(2);
      expect(parsed.value.proposals[0]?.regression_checks).toHaveLength(2);
      expect(parsed.value.proposals[1]?.history).toEqual([]);
    }
    const empty = validModel();
    empty.proposals = [];
    expect(parseOptimizationReadModel(empty).ok).toBe(true);
  });

  it('rejects malformed top-level shapes, missing or extra keys and unsupported schema version', () => {
    expect(parseOptimizationReadModel(null)).toEqual(FAIL);
    expect(parseOptimizationReadModel([])).toEqual(FAIL);
    expect(parseOptimizationReadModel('payload')).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => delete m.mode))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.extra = true)))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.schema_version = 2)))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.schema_version = '1')))).toEqual(FAIL);
  });

  it('rejects an invalid project id or captured_at bound', () => {
    expect(parseOptimizationReadModel(mutateModel((m) => (m.project_id = '')))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.project_id = 'global')))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.project_id = 'bad id')))).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(mutateModel((m) => (m.project_id = 'p'.repeat(129)))),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(mutateModel((m) => (m.project_id = 'p'.repeat(128)))).ok,
    ).toBe(true);
    expect(
      parseOptimizationReadModel(mutateModel((m) => (m.project_id = 'project_1:x.y-z'))).ok,
    ).toBe(true);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.captured_at = -1)))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.captured_at = 1.5)))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.captured_at = '1768004000')))).toEqual(
      FAIL,
    );
    expect(
      parseOptimizationReadModel(
        mutateModel((m) => (m.captured_at = OPTIMIZATION_UNIX_SECONDS_MAX + 1)),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(mutateModel((m) => (m.captured_at = Number.MAX_SAFE_INTEGER))),
    ).toEqual(FAIL);
  });

  it('rejects an unknown mode and malformed proposal lists and truncation rules', () => {
    expect(parseOptimizationReadModel(mutateModel((m) => (m.mode = 'automatic')))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.mode = null)))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.proposals = {})))).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateModel((m) => {
          const proposals = m.proposals as OptimizationProposal[];
          m.proposals = Array.from({ length: 17 }, (_, index) => ({
            ...structuredClone(proposals[0]),
            proposal_id: `proposal-${String(index).padStart(2, '0')}`,
            history: [],
          }));
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(mutateModel((m) => (m.proposals_truncated = 'false'))),
    ).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateModel((m) => (m.proposals_truncated = true)))).toEqual(
      FAIL,
    );

    const sixteen = mutateModel((m) => {
      const template = structuredClone(validProposalB());
      m.proposals = Array.from({ length: 16 }, (_, index) => ({
        ...template,
        proposal_id: `proposal-${String(index).padStart(2, '0')}`,
      }));
      m.proposals_truncated = true;
    });
    expect(parseOptimizationReadModel(sixteen).ok).toBe(true);
    const sixteenNotTruncated = structuredClone(sixteen) as Record<string, unknown>;
    sixteenNotTruncated.proposals_truncated = false;
    expect(parseOptimizationReadModel(sixteenNotTruncated)).toEqual(FAIL);
  });

  it('rejects missing or extra proposal keys and invalid identifiers', () => {
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => delete p.objective))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.extra = 'x')))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.proposal_id = '')))).toEqual(
      FAIL,
    );
    expect(
      parseOptimizationReadModel(mutateProposal((_m, p) => (p.proposal_id = 'bad id'))),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(mutateProposal((_m, p) => (p.proposal_id = 'p'.repeat(65)))),
    ).toEqual(FAIL);
  });

  it('rejects invalid objective, scope and rollback plan text', () => {
    for (const key of ['objective', 'scope', 'rollback_plan']) {
      expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p[key] = '')))).toEqual(FAIL);
      expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p[key] = 42)))).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(mutateProposal((_m, p) => (p[key] = 'bad\u0007text'))),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(mutateProposal((_m, p) => (p[key] = 'bad\u007ftext'))),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(mutateProposal((_m, p) => (p[key] = 'bad\u0085text'))),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(mutateProposal((_m, p) => (p[key] = 'line\nbreak'))),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(
          mutateProposal((_m, p) => (p[key] = '😀'.repeat(OPTIMIZATION_TEXT_MAX_CHARS))),
        ).ok,
      ).toBe(true);
      expect(
        parseOptimizationReadModel(
          mutateProposal((_m, p) => (p[key] = '😀'.repeat(OPTIMIZATION_TEXT_MAX_CHARS + 1))),
        ),
      ).toEqual(FAIL);
    }
  });

  it('rejects unknown target, status, risk and evidence label vocabulary values', () => {
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.target = 'prompts')))).toEqual(
      FAIL,
    );
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.status = 'applied')))).toEqual(
      FAIL,
    );
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.risk = 'critical')))).toEqual(
      FAIL,
    );
    expect(
      parseOptimizationReadModel(mutateProposal((_m, p) => (p.evidence_label = 'guess'))),
    ).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.revision = 0)))).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => (p.revision = OPTIMIZATION_REVISION_MAX + 1)),
      ),
    ).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.revision = 1.5)))).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.reversible = 'true')))).toEqual(
      FAIL,
    );
    expect(
      parseOptimizationReadModel(mutateProposal((_m, p) => (p.rollback_available = 1))),
    ).toEqual(FAIL);
  });

  it('rejects malformed metric objects and the unknown value and unit rules', () => {
    for (const key of ['baseline', 'expected_benefit', 'measured_benefit', 'overhead']) {
      expect(parseOptimizationReadModel(mutateProposal((_m, p) => delete p[key]))).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(mutateProposal((_m, p) => (p[key] = { label: 'measured' }))),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(
          mutateProposal((_m, p) => ((p[key] as Record<string, unknown>).extra = 1)),
        ),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(
          mutateProposal((_m, p) => {
            const metric = p[key] as Record<string, unknown>;
            metric.label = 'unknown';
            metric.value = 0;
          }),
        ),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(
          mutateProposal((_m, p) => ((p[key] as Record<string, unknown>).value = null)),
        ),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(
          mutateProposal((_m, p) => ((p[key] as Record<string, unknown>).value = -1)),
        ),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(
          mutateProposal((_m, p) => ((p[key] as Record<string, unknown>).value = 2.5)),
        ),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(
          mutateProposal(
            (_m, p) => ((p[key] as Record<string, unknown>).value = OPTIMIZATION_VALUE_MAX + 1),
          ),
        ),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(
          mutateProposal((_m, p) => ((p[key] as Record<string, unknown>).unit = 'bytes')),
        ),
      ).toEqual(FAIL);
      expect(
        parseOptimizationReadModel(
          mutateProposal((_m, p) => ((p[key] as Record<string, unknown>).label = 'stated')),
        ),
      ).toEqual(FAIL);
    }
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          const metric = p.baseline as Record<string, unknown>;
          metric.label = 'unknown';
          metric.value = null;
        }),
      ).ok,
    ).toBe(true);
    expect(
      parseOptimizationReadModel(
        mutateProposal(
          (_m, p) => ((p.baseline as Record<string, unknown>).value = OPTIMIZATION_VALUE_MAX),
        ),
      ).ok,
    ).toBe(true);
  });

  it('rejects malformed regression check rows, bounds, duplicates and order', () => {
    expect(
      parseOptimizationReadModel(mutateProposal((_m, p) => (p.regression_checks = {}))),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.regression_checks = Array.from(
            { length: OPTIMIZATION_MAX_REGRESSION_CHECKS + 1 },
            (_, index) => ({ id: `check-${index}`, outcome: 'passed' }),
          );
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.regression_checks = [
            { id: 'check-b', outcome: 'passed' },
            { id: 'check-a', outcome: 'failed' },
          ];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.regression_checks = [
            { id: 'check-a', outcome: 'passed' },
            { id: 'check-a', outcome: 'failed' },
          ];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.regression_checks = [{ id: 'check-a' }];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.regression_checks = [{ id: 'check-a', outcome: 'passed', extra: 1 }];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.regression_checks = [{ id: 'bad id', outcome: 'passed' }];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.regression_checks = [{ id: 'c'.repeat(65), outcome: 'passed' }];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.regression_checks = [{ id: 'check-a', outcome: 'skipped' }];
        }),
      ),
    ).toEqual(FAIL);
  });

  it('enforces the approval state, actor token and actor-null invariants', () => {
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.approval = {})))).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => ((p.approval as Record<string, unknown>).extra = 'x')),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => ((p.approval as Record<string, unknown>).state = 'granted')),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => ((p.approval as Record<string, unknown>).actor = 'bad actor')),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal(
          (_m, p) => ((p.approval as Record<string, unknown>).actor = 'a'.repeat(129)),
        ),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          const approval = p.approval as Record<string, unknown>;
          approval.state = 'pending';
          approval.actor = 'owner';
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          const approval = p.approval as Record<string, unknown>;
          approval.state = 'not_required';
          approval.actor = 'owner';
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          const approval = p.approval as Record<string, unknown>;
          approval.state = 'approved';
          approval.actor = null;
        }),
      ).ok,
    ).toBe(true);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          const approval = p.approval as Record<string, unknown>;
          approval.state = 'denied';
          approval.actor = 'owner';
        }),
      ).ok,
    ).toBe(true);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          const approval = p.approval as Record<string, unknown>;
          approval.state = 'approved';
          approval.actor = 'a'.repeat(128);
        }),
      ).ok,
    ).toBe(true);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          const approval = p.approval as Record<string, unknown>;
          approval.state = 'not_required';
          approval.actor = null;
        }),
      ).ok,
    ).toBe(true);
  });

  it('enforces updated_at and history bounds, order and invariants', () => {
    expect(
      parseOptimizationReadModel(mutateProposal((_m, p) => (p.updated_at = 1_768_004_001))),
    ).toEqual(FAIL);
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.updated_at = -1)))).toEqual(
      FAIL,
    );
    expect(parseOptimizationReadModel(mutateProposal((_m, p) => (p.history = {})))).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = Array.from({ length: OPTIMIZATION_MAX_HISTORY + 1 }, (_, i) => ({
            revision: i + 1,
            status: 'proposed',
            recorded_at: 1_767_996_400,
          }));
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [
            { revision: 2, status: 'adopted', recorded_at: 1_767_996_400 },
            { revision: 1, status: 'proposed', recorded_at: 1_767_996_401 },
          ];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [
            { revision: 1, status: 'proposed', recorded_at: 1_767_996_400 },
            { revision: 1, status: 'adopted', recorded_at: 1_767_996_401 },
          ];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [
            { revision: 1, status: 'proposed', recorded_at: 1_767_996_400 },
            { revision: 3, status: 'adopted', recorded_at: 1_767_996_400 },
          ];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [{ revision: 2, status: 'proposed', recorded_at: 1_767_996_400 }];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [{ revision: 1, status: 'adopted', recorded_at: 1_767_996_400 }];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [
            { revision: 1, status: 'proposed', recorded_at: 1_768_004_001 },
            { revision: 2, status: 'adopted', recorded_at: 1_767_996_400 },
          ];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [{ revision: 2, status: 'adopted' }];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [{ revision: 2, status: 'adopted', recorded_at: 1_767_996_400, extra: 1 }];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [{ revision: 2, status: 'unknown', recorded_at: 1_767_996_400 }];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateProposal((_m, p) => {
          p.history = [{ revision: 2, status: 'adopted', recorded_at: 1.5 }];
        }),
      ),
    ).toEqual(FAIL);
  });

  it('rejects duplicate or descending proposal order', () => {
    expect(
      parseOptimizationReadModel(
        mutateModel((m) => {
          const proposals = m.proposals as OptimizationProposal[];
          m.proposals = [proposals[1], proposals[0]];
        }),
      ),
    ).toEqual(FAIL);
    expect(
      parseOptimizationReadModel(
        mutateModel((m) => {
          const proposals = m.proposals as OptimizationProposal[];
          m.proposals = [proposals[0], structuredClone(proposals[0])];
        }),
      ),
    ).toEqual(FAIL);
  });

  it('refuses content-bearing and secret-shaped extra keys without echoing a canary', () => {
    const keys = [
      'instructions',
      'skill_body',
      'prompt',
      'goal',
      'diff',
      'content',
      'output',
      'reasoning',
      'message',
      'secret',
      'token',
    ];
    for (const key of keys) {
      const topLevel = mutateModel((m) => (m[key] = CANARY));
      const topResult = parseOptimizationReadModel(topLevel);
      expect(topResult).toEqual(FAIL);
      expect(JSON.stringify(topResult)).not.toContain(CANARY);

      const proposalLevel = mutateProposal((_m, p) => (p[key] = CANARY));
      const proposalResult = parseOptimizationReadModel(proposalLevel);
      expect(proposalResult).toEqual(FAIL);
      expect(JSON.stringify(proposalResult)).not.toContain(CANARY);
    }
    const nested = mutateProposal((_m, p) => {
      (p.baseline as Record<string, unknown>).prompt = CANARY;
      (p.approval as Record<string, unknown>).secret = CANARY;
      (p.regression_checks as Record<string, unknown>[])[0]!.content = CANARY;
      (p.history as Record<string, unknown>[])[0]!.message = CANARY;
    });
    const nestedResult = parseOptimizationReadModel(nested);
    expect(nestedResult).toEqual(FAIL);
    expect(JSON.stringify(nestedResult)).not.toContain(CANARY);
  });
});

describe('optimization view model', () => {
  it('derives proposal views with labels, icons and values', () => {
    const view = buildOptimizationView(validModel());
    expect(view.capturedAt).toBe(1_768_004_000);
    expect(view.mode).toBe('suggest');
    expect(view.modeLabel).toBe('Suggest');
    expect(view.modeIcon).toBe('ph-lightbulb');
    expect(view.proposalCount).toBe(2);
    expect(view.proposalCountText).toBe('2 recorded proposals');
    expect(view.proposalsTruncated).toBe(false);

    const a = view.proposals[0]!;
    expect(a.proposalId).toBe('proposal-a');
    expect(a.statusLabel).toBe('Adopted');
    expect(a.statusIcon).toBe('ph-check-circle');
    expect(a.targetLabel).toBe('Instructions');
    expect(a.targetIcon).toBe('ph-file-text');
    expect(a.riskLabel).toBe('Low');
    expect(a.riskIcon).toBe('ph-shield-check');
    expect(a.revision).toBe(2);
    expect(a.reversibleText).toBe('Yes');
    expect(a.evidenceLabelText).toBe('Measured');
    expect(a.evidenceLabelIcon).toBe('ph-gauge');
    expect(a.baseline.metricLabel).toBe('Baseline');
    expect(a.baseline.labelText).toBe('Measured');
    expect(a.baseline.valueText).toBe('100 count');
    expect(a.expectedBenefit.metricLabel).toBe('Expected benefit');
    expect(a.expectedBenefit.valueText).toBe('20 percent');
    expect(a.measuredBenefit.metricLabel).toBe('Measured benefit');
    expect(a.measuredBenefit.valueText).toBe('18 percent');
    expect(a.overhead.metricLabel).toBe('Overhead');
    expect(a.overhead.valueText).toBe('500 tokens');
    expect(a.regressionChecks).toEqual([
      {
        id: 'check-a',
        outcome: 'passed',
        outcomeLabel: 'Passed',
        outcomeIcon: 'ph-check-circle',
      },
      {
        id: 'check-b',
        outcome: 'failed',
        outcomeLabel: 'Failed',
        outcomeIcon: 'ph-x-circle',
      },
    ]);
    expect(a.approvalState).toBe('approved');
    expect(a.approvalStateLabel).toBe('Approved');
    expect(a.approvalStateIcon).toBe('ph-check-circle');
    expect(a.approvalActorText).toBe('owner');
    expect(a.rollbackPlan).toBe('Restore the previous project instruction set.');
    expect(a.rollbackAvailableText).toBe('Yes');
    expect(a.updatedAtText).toBe('2026-01-09 22:06 UTC');
    expect(a.history).toEqual([
      {
        revision: 1,
        status: 'proposed',
        statusLabel: 'Proposed',
        statusIcon: 'ph-lightbulb',
        recordedAtText: '2026-01-08 22:06 UTC',
      },
      {
        revision: 2,
        status: 'adopted',
        statusLabel: 'Adopted',
        statusIcon: 'ph-check-circle',
        recordedAtText: '2026-01-09 22:06 UTC',
      },
    ]);

    const b = view.proposals[1]!;
    expect(b.targetLabel).toBe('Skills');
    expect(b.statusLabel).toBe('Proposed');
    expect(b.riskLabel).toBe('Medium');
    expect(b.reversibleText).toBe('No');
    expect(b.evidenceLabelText).toBe('Provider reported');
    expect(b.baseline.valueText).toBe('2000 tokens');
    expect(b.expectedBenefit.label).toBe('unknown');
    expect(b.expectedBenefit.labelText).toBe('Unknown');
    expect(b.expectedBenefit.value).toBeNull();
    expect(b.expectedBenefit.valueText).toBe('Unknown');
    expect(b.measuredBenefit.valueText).toBe('Unknown');
    expect(b.overhead.valueText).toBe('100 tokens');
    expect(b.regressionChecks).toEqual([]);
    expect(b.approvalActorText).toBe('None');
    expect(b.approvalStateLabel).toBe('Pending');
    expect(b.rollbackAvailableText).toBe('No');
    expect(b.history).toEqual([]);
  });

  it('formats counts, values and truncation state', () => {
    const single = validModel();
    single.proposals = [validProposalA()];
    const singleView = buildOptimizationView(single);
    expect(singleView.proposalCount).toBe(1);
    expect(singleView.proposalCountText).toBe('1 recorded proposal');

    const truncated = validModel();
    truncated.proposals_truncated = true;
    expect(buildOptimizationView(truncated).proposalsTruncated).toBe(true);

    expect(optimizationValueText(null)).toBe('Unknown');
    expect(optimizationValueText(null, 'percent')).toBe('Unknown');
    expect(optimizationValueText(0, 'count')).toBe('0 count');
    expect(optimizationValueText(12, 'percent')).toBe('12 percent');
    expect(optimizationValueText(12)).toBe('12');
    expect(optimizationValueText(1, 'tokens')).toBe('1 tokens');
  });

  it('is deterministic and does not mutate its input', () => {
    const model = validModel();
    const snapshot = JSON.stringify(model);
    const parsed = parseOptimizationReadModel(model);
    expect(parsed.ok).toBe(true);
    expect(JSON.stringify(model)).toBe(snapshot);
    const first = buildOptimizationView(model);
    const second = buildOptimizationView(model);
    expect(second).toEqual(first);
    expect(JSON.stringify(model)).toBe(snapshot);
    const rejected = mutateProposal((_m, p) => {
      p.regression_checks = [{ id: 'c'.repeat(65), outcome: 'passed' }];
    });
    const rejectedSnapshot = JSON.stringify(rejected);
    expect(parseOptimizationReadModel(rejected)).toEqual(FAIL);
    expect(JSON.stringify(rejected)).toBe(rejectedSnapshot);
  });
});
