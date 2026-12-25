import { describe, expect, it } from 'vitest';
import {
  FIXTURE_ACHIEVEMENTS_INVALID,
  FIXTURE_DIFF_LINE_MAX,
  FIXTURE_ETA_INVALID,
  FIXTURE_EVENT_INVALID,
  FIXTURE_EXTENSION_INVALID,
  FIXTURE_INVALID,
  FIXTURE_ANALYTICS_INVALID,
  FIXTURE_KNOWLEDGE_INVALID,
  FIXTURE_MODEL_DISPLAY_INVALID,
  FIXTURE_SCHEDULER_INVALID,
  FIXTURE_OPTIMIZATION_INVALID,
  FIXTURE_SECURITY_INVALID,
  FIXTURE_VAULT_INVALID,
  validateShellFixture,
} from '@synapbench/design-system';
import { fixture } from '../src/fixtures';

describe('shared fixture validation', () => {
  it('accepts the shared app fixture', () => {
    const parsed = validateShellFixture(fixture);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.label).toBe('Local simulation');
      expect(parsed.value.scenarios.length).toBe(4);
      expect(parsed.value.knowledge).not.toBeNull();
      expect(parsed.value.knowledge?.entries).toHaveLength(8);
      expect(parsed.value.knowledge?.preferences).toHaveLength(3);
      expect(parsed.value.knowledge?.exclusions).toHaveLength(4);
      expect(parsed.value.vault).not.toBeNull();
      expect(parsed.value.vault?.vault.state).toBe('locked');
      expect(parsed.value.vault?.credentials).toHaveLength(4);
      expect(parsed.value.extensions).not.toBeNull();
      expect(parsed.value.extensions?.extensions).toHaveLength(3);
      expect(parsed.value.extensions?.advisories).toHaveLength(2);
      expect(parsed.value.security).not.toBeNull();
      expect(parsed.value.security?.entries).toHaveLength(14);
      expect(parsed.value.security?.truncated).toBe(false);
      expect(parsed.value.analytics).not.toBeNull();
      expect(parsed.value.analytics?.categories).toHaveLength(11);
      expect(parsed.value.analytics?.filters).toHaveLength(4);
      expect(parsed.value.analytics?.categories[0]?.metrics.length).toBeGreaterThan(0);
      expect(parsed.value.analytics?.categories[10]?.truncated).toBe(true);
      expect(parsed.value.scheduler).not.toBeNull();
      expect(parsed.value.scheduler?.triggers).toHaveLength(3);
      expect(parsed.value.scheduler?.triggers.map((trigger) => trigger.kind)).toEqual([
        'recurring',
        'one_time',
        'interval',
      ]);
      expect(parsed.value.scheduler?.triggers.map((trigger) => trigger.state)).toEqual([
        'enabled',
        'disabled',
        'cancelled',
      ]);
      expect(parsed.value.scheduler?.triggers[0]?.firings).toHaveLength(64);
      expect(parsed.value.scheduler?.triggers[0]?.firings_truncated).toBe(true);
      expect(
        parsed.value.scheduler?.triggers[0]?.firings.some(
          (firing) => firing.outcome === 'skipped_nonexistent_time',
        ),
      ).toBe(true);
      expect(parsed.value.scheduler?.triggers[0]?.window).toEqual({
        start_minute: 180,
        end_minute: 300,
      });
      expect(parsed.value.scheduler?.triggers[0]?.budget?.total_tokens).toBe(20_000);
      expect(parsed.value.scheduler?.triggers[2]?.plan.outcome).toBe('cancelled');
      expect(parsed.value.scheduler?.triggers_truncated).toBe(false);
      expect(parsed.value.optimization).not.toBeNull();
      expect(parsed.value.optimization?.mode).toBe('suggest');
      expect(parsed.value.optimization?.proposals).toHaveLength(3);
      expect(parsed.value.optimization?.proposals.map((proposal) => proposal.target)).toEqual([
        'instructions',
        'routing',
        'skills',
      ]);
      expect(parsed.value.optimization?.proposals.map((proposal) => proposal.status)).toEqual([
        'adopted',
        'deferred',
        'proposed',
      ]);
      expect(parsed.value.optimization?.proposals[1]?.measured_benefit.value).toBeNull();
      expect(parsed.value.optimization?.proposals[0]?.regression_checks[1]?.outcome).toBe('failed');
      expect(parsed.value.optimization?.proposals[1]?.approval).toEqual({
        state: 'denied',
        actor: 'owner',
      });
      expect(parsed.value.optimization?.proposals[2]?.approval).toEqual({
        state: 'pending',
        actor: null,
      });
      expect(parsed.value.optimization?.proposals[2]?.reversible).toBe(false);
      expect(parsed.value.optimization?.proposals[2]?.history).toEqual([]);
      expect(parsed.value.optimization?.proposals_truncated).toBe(false);
      expect(parsed.value.achievements?.profile_id).toBe('owner-profile');
      expect(parsed.value.achievements?.unlocked_count).toBe(3);
      expect(parsed.value.achievements?.unseen_count).toBe(2);
      expect(parsed.value.achievements?.goals).toHaveLength(17);
      expect(parsed.value.modelDisplay?.activeAccountId).toBe('openai-work');
      expect(parsed.value.modelDisplay?.accounts).toHaveLength(3);
      expect(parsed.value.modelDisplay?.quotaUsage?.snapshots).toHaveLength(7);
    }
  });

  it('fails closed on a malformed model display and accepts an absent one', () => {
    const badSnapshot = structuredClone(fixture) as unknown as Record<string, unknown>;
    const display = badSnapshot.modelDisplay as {
      quotaUsage: { snapshots: Record<string, unknown>[] };
    };
    display.quotaUsage.snapshots[0]!.used_value = null;
    expect(validateShellFixture(badSnapshot)).toEqual({
      ok: false,
      label: FIXTURE_MODEL_DISPLAY_INVALID,
    });

    const subscriptionPrice = structuredClone(fixture) as unknown as Record<string, unknown>;
    const accounts = (subscriptionPrice.modelDisplay as { accounts: Record<string, unknown>[] })
      .accounts;
    accounts[0]!.priceLabel = '$0.01';
    expect(validateShellFixture(subscriptionPrice)).toEqual({
      ok: false,
      label: FIXTURE_MODEL_DISPLAY_INVALID,
    });

    const crossProject = structuredClone(fixture) as unknown as Record<string, unknown>;
    (crossProject.modelDisplay as { quotaUsage: { project_id: string } }).quotaUsage.project_id =
      'project-other';
    expect(validateShellFixture(crossProject)).toEqual({
      ok: false,
      label: FIXTURE_MODEL_DISPLAY_INVALID,
    });

    const absent = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete absent.modelDisplay;
    const parsed = validateShellFixture(absent);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.modelDisplay).toBeNull();
    }
  });

  it('fails closed on a malformed achievements read model and accepts an absent one', () => {
    const hiddenLeak = structuredClone(fixture) as unknown as Record<string, unknown>;
    const hiddenGoals = (hiddenLeak.achievements as Record<string, unknown>).goals as Record<
      string,
      unknown
    >[];
    hiddenGoals[11]!.name = 'Night Shift';
    expect(validateShellFixture(hiddenLeak)).toEqual({
      ok: false,
      label: FIXTURE_ACHIEVEMENTS_INVALID,
    });

    const wrongTotal = structuredClone(fixture) as unknown as Record<string, unknown>;
    (wrongTotal.achievements as Record<string, unknown>).total_count = 16;
    expect(validateShellFixture(wrongTotal)).toEqual({
      ok: false,
      label: FIXTURE_ACHIEVEMENTS_INVALID,
    });

    const unlockedMasked = structuredClone(fixture) as unknown as Record<string, unknown>;
    const maskedGoals = (unlockedMasked.achievements as Record<string, unknown>).goals as Record<
      string,
      unknown
    >[];
    maskedGoals[11]!.unlocked = true;
    expect(validateShellFixture(unlockedMasked)).toEqual({
      ok: false,
      label: FIXTURE_ACHIEVEMENTS_INVALID,
    });

    const absent = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete absent.achievements;
    const parsed = validateShellFixture(absent);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.achievements).toBeNull();
    }
  });

  it('fails closed on a malformed knowledge read model and accepts an absent one', () => {
    const badSchema = structuredClone(fixture) as unknown as Record<string, unknown>;
    (badSchema.knowledge as Record<string, unknown>).schema_version = 2;
    expect(validateShellFixture(badSchema)).toEqual({
      ok: false,
      label: FIXTURE_KNOWLEDGE_INVALID,
    });

    const crossProject = structuredClone(fixture) as unknown as Record<string, unknown>;
    (crossProject.knowledge as Record<string, unknown>).project_id = 'project-other';
    expect(validateShellFixture(crossProject)).toEqual({
      ok: false,
      label: FIXTURE_KNOWLEDGE_INVALID,
    });

    const unsorted = structuredClone(fixture) as unknown as Record<string, unknown>;
    const entries = (unsorted.knowledge as Record<string, unknown>).entries as unknown[];
    (unsorted.knowledge as Record<string, unknown>).entries = [entries[1], entries[0]];
    expect(validateShellFixture(unsorted)).toEqual({
      ok: false,
      label: FIXTURE_KNOWLEDGE_INVALID,
    });

    const absent = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete absent.knowledge;
    const parsed = validateShellFixture(absent);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.knowledge).toBeNull();
    }
  });

  it('fails closed on a malformed vault read model and accepts an absent one', () => {
    const vaultCanary = 'canary-fixture-vault-secret-9a2e';
    const badSchema = structuredClone(fixture) as unknown as Record<string, unknown>;
    (badSchema.vault as Record<string, unknown>).schema_version = 2;
    expect(validateShellFixture(badSchema)).toEqual({
      ok: false,
      label: FIXTURE_VAULT_INVALID,
    });

    const crossProject = structuredClone(fixture) as unknown as Record<string, unknown>;
    (crossProject.vault as Record<string, unknown>).project_id = 'project-other';
    expect(validateShellFixture(crossProject)).toEqual({
      ok: false,
      label: FIXTURE_VAULT_INVALID,
    });

    const unsorted = structuredClone(fixture) as unknown as Record<string, unknown>;
    const credentials = (unsorted.vault as Record<string, unknown>).credentials as unknown[];
    (unsorted.vault as Record<string, unknown>).credentials = [
      credentials[1],
      credentials[0],
      credentials[2],
      credentials[3],
    ];
    expect(validateShellFixture(unsorted)).toEqual({
      ok: false,
      label: FIXTURE_VAULT_INVALID,
    });

    const secretBearing = structuredClone(fixture) as unknown as Record<string, unknown>;
    const secretRow = (
      (secretBearing.vault as Record<string, unknown>).credentials as Record<string, unknown>[]
    )[0]!;
    secretRow.secret_value = vaultCanary;
    const secretResult = validateShellFixture(secretBearing);
    expect(secretResult).toEqual({ ok: false, label: FIXTURE_VAULT_INVALID });
    expect(JSON.stringify(secretResult)).not.toContain(vaultCanary);

    const absent = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete absent.vault;
    const parsed = validateShellFixture(absent);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.vault).toBeNull();
    }
  });

  it('fails closed on a malformed extension read model and accepts an absent one', () => {
    const extensionCanary = 'canary-fixture-extension-body-7c3d';
    const badSchema = structuredClone(fixture) as unknown as Record<string, unknown>;
    (badSchema.extensions as Record<string, unknown>).schema_version = 2;
    expect(validateShellFixture(badSchema)).toEqual({
      ok: false,
      label: FIXTURE_EXTENSION_INVALID,
    });

    const crossProject = structuredClone(fixture) as unknown as Record<string, unknown>;
    (crossProject.extensions as Record<string, unknown>).project_id = 'project-other';
    expect(validateShellFixture(crossProject)).toEqual({
      ok: false,
      label: FIXTURE_EXTENSION_INVALID,
    });

    const unsorted = structuredClone(fixture) as unknown as Record<string, unknown>;
    const rows = (unsorted.extensions as Record<string, unknown>).extensions as unknown[];
    (unsorted.extensions as Record<string, unknown>).extensions = [rows[1], rows[0], rows[2]];
    expect(validateShellFixture(unsorted)).toEqual({
      ok: false,
      label: FIXTURE_EXTENSION_INVALID,
    });

    const bodyBearing = structuredClone(fixture) as unknown as Record<string, unknown>;
    const bodyRow = (
      (bodyBearing.extensions as Record<string, unknown>).extensions as Record<string, unknown>[]
    )[0]!;
    bodyRow.instruction_body = extensionCanary;
    const bodyResult = validateShellFixture(bodyBearing);
    expect(bodyResult).toEqual({ ok: false, label: FIXTURE_EXTENSION_INVALID });
    expect(JSON.stringify(bodyResult)).not.toContain(extensionCanary);

    const absent = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete absent.extensions;
    const parsed = validateShellFixture(absent);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.extensions).toBeNull();
    }
  });

  it('fails closed on a malformed security read model and accepts an absent one', () => {
    const securityCanary = 'canary-fixture-security-detail-8b4e';
    const badSchema = structuredClone(fixture) as unknown as Record<string, unknown>;
    (badSchema.security as Record<string, unknown>).schema_version = 2;
    expect(validateShellFixture(badSchema)).toEqual({
      ok: false,
      label: FIXTURE_SECURITY_INVALID,
    });

    const crossProject = structuredClone(fixture) as unknown as Record<string, unknown>;
    (crossProject.security as Record<string, unknown>).project_id = 'project-other';
    expect(validateShellFixture(crossProject)).toEqual({
      ok: false,
      label: FIXTURE_SECURITY_INVALID,
    });

    const unsorted = structuredClone(fixture) as unknown as Record<string, unknown>;
    const entries = (unsorted.security as Record<string, unknown>).entries as unknown[];
    (unsorted.security as Record<string, unknown>).entries = [
      entries[1],
      entries[0],
      ...entries.slice(2),
    ];
    expect(validateShellFixture(unsorted)).toEqual({
      ok: false,
      label: FIXTURE_SECURITY_INVALID,
    });

    const detailBearing = structuredClone(fixture) as unknown as Record<string, unknown>;
    const detailRow = (
      (detailBearing.security as Record<string, unknown>).entries as Record<string, unknown>[]
    )[0]!;
    detailRow.detail = securityCanary;
    const detailResult = validateShellFixture(detailBearing);
    expect(detailResult).toEqual({ ok: false, label: FIXTURE_SECURITY_INVALID });
    expect(JSON.stringify(detailResult)).not.toContain(securityCanary);

    const absent = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete absent.security;
    const parsed = validateShellFixture(absent);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.security).toBeNull();
    }
  });

  it('fails closed on a malformed analytics read model and accepts an absent one', () => {
    const analyticsCanary = 'canary-fixture-analytics-prompt-4d7a';
    const badSchema = structuredClone(fixture) as unknown as Record<string, unknown>;
    (badSchema.analytics as Record<string, unknown>).schema_version = 2;
    expect(validateShellFixture(badSchema)).toEqual({
      ok: false,
      label: FIXTURE_ANALYTICS_INVALID,
    });

    const crossProject = structuredClone(fixture) as unknown as Record<string, unknown>;
    (crossProject.analytics as Record<string, unknown>).project_id = 'project-other';
    expect(validateShellFixture(crossProject)).toEqual({
      ok: false,
      label: FIXTURE_ANALYTICS_INVALID,
    });

    const unordered = structuredClone(fixture) as unknown as Record<string, unknown>;
    const categories = (unordered.analytics as Record<string, unknown>).categories as unknown[];
    (unordered.analytics as Record<string, unknown>).categories = [
      categories[1],
      categories[0],
      ...categories.slice(2),
    ];
    expect(validateShellFixture(unordered)).toEqual({
      ok: false,
      label: FIXTURE_ANALYTICS_INVALID,
    });

    const contentBearing = structuredClone(fixture) as unknown as Record<string, unknown>;
    const contentCategory = (
      (contentBearing.analytics as Record<string, unknown>).categories as Record<string, unknown>[]
    )[0]!;
    contentCategory.prompt = analyticsCanary;
    const contentResult = validateShellFixture(contentBearing);
    expect(contentResult).toEqual({ ok: false, label: FIXTURE_ANALYTICS_INVALID });
    expect(JSON.stringify(contentResult)).not.toContain(analyticsCanary);

    const unknownNumeric = structuredClone(fixture) as unknown as Record<string, unknown>;
    const unknownCategory = (
      (unknownNumeric.analytics as Record<string, unknown>).categories as Record<string, unknown>[]
    )[10]!;
    const unknownMetric = (unknownCategory.metrics as Record<string, unknown>[])[0]!;
    expect(unknownMetric.label).toBe('unknown');
    unknownMetric.value = 0;
    expect(validateShellFixture(unknownNumeric)).toEqual({
      ok: false,
      label: FIXTURE_ANALYTICS_INVALID,
    });

    const absent = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete absent.analytics;
    const parsed = validateShellFixture(absent);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.analytics).toBeNull();
    }
  });

  it('fails closed on a malformed scheduler read model and accepts an absent one', () => {
    const schedulerCanary = 'canary-fixture-scheduler-template-9b2c';
    const badSchema = structuredClone(fixture) as unknown as Record<string, unknown>;
    (badSchema.scheduler as Record<string, unknown>).schema_version = 2;
    expect(validateShellFixture(badSchema)).toEqual({
      ok: false,
      label: FIXTURE_SCHEDULER_INVALID,
    });

    const crossProject = structuredClone(fixture) as unknown as Record<string, unknown>;
    (crossProject.scheduler as Record<string, unknown>).project_id = 'project-other';
    expect(validateShellFixture(crossProject)).toEqual({
      ok: false,
      label: FIXTURE_SCHEDULER_INVALID,
    });

    const unordered = structuredClone(fixture) as unknown as Record<string, unknown>;
    const triggers = (unordered.scheduler as Record<string, unknown>).triggers as unknown[];
    (unordered.scheduler as Record<string, unknown>).triggers = [
      triggers[1],
      triggers[0],
      ...triggers.slice(2),
    ];
    expect(validateShellFixture(unordered)).toEqual({
      ok: false,
      label: FIXTURE_SCHEDULER_INVALID,
    });

    const contentBearing = structuredClone(fixture) as unknown as Record<string, unknown>;
    const contentTrigger = (
      (contentBearing.scheduler as Record<string, unknown>).triggers as Record<string, unknown>[]
    )[0]!;
    contentTrigger.template = schedulerCanary;
    const contentResult = validateShellFixture(contentBearing);
    expect(contentResult).toEqual({ ok: false, label: FIXTURE_SCHEDULER_INVALID });
    expect(JSON.stringify(contentResult)).not.toContain(schedulerCanary);

    const inconsistentSlot = structuredClone(fixture) as unknown as Record<string, unknown>;
    const slotTrigger = (
      (inconsistentSlot.scheduler as Record<string, unknown>).triggers as Record<string, unknown>[]
    )[0]!;
    (slotTrigger.plan as Record<string, unknown>).scheduled_slot = null;
    expect(validateShellFixture(inconsistentSlot)).toEqual({
      ok: false,
      label: FIXTURE_SCHEDULER_INVALID,
    });

    const absent = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete absent.scheduler;
    const parsed = validateShellFixture(absent);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.scheduler).toBeNull();
    }
  });

  it('fails closed on a malformed optimization read model and accepts an absent one', () => {
    const optimizationCanary = 'canary-fixture-optimization-secret-4c1d';
    const badSchema = structuredClone(fixture) as unknown as Record<string, unknown>;
    (badSchema.optimization as Record<string, unknown>).schema_version = 2;
    expect(validateShellFixture(badSchema)).toEqual({
      ok: false,
      label: FIXTURE_OPTIMIZATION_INVALID,
    });

    const crossProject = structuredClone(fixture) as unknown as Record<string, unknown>;
    (crossProject.optimization as Record<string, unknown>).project_id = 'project-other';
    expect(validateShellFixture(crossProject)).toEqual({
      ok: false,
      label: FIXTURE_OPTIMIZATION_INVALID,
    });

    const unordered = structuredClone(fixture) as unknown as Record<string, unknown>;
    const proposals = (unordered.optimization as Record<string, unknown>).proposals as unknown[];
    (unordered.optimization as Record<string, unknown>).proposals = [
      proposals[1],
      proposals[0],
      ...proposals.slice(2),
    ];
    expect(validateShellFixture(unordered)).toEqual({
      ok: false,
      label: FIXTURE_OPTIMIZATION_INVALID,
    });

    const contentBearing = structuredClone(fixture) as unknown as Record<string, unknown>;
    const contentProposal = (
      (contentBearing.optimization as Record<string, unknown>).proposals as Record<
        string,
        unknown
      >[]
    )[0]!;
    contentProposal.prompt = optimizationCanary;
    const contentResult = validateShellFixture(contentBearing);
    expect(contentResult).toEqual({ ok: false, label: FIXTURE_OPTIMIZATION_INVALID });
    expect(JSON.stringify(contentResult)).not.toContain(optimizationCanary);

    const unknownZero = structuredClone(fixture) as unknown as Record<string, unknown>;
    const unknownProposal = (
      (unknownZero.optimization as Record<string, unknown>).proposals as Record<string, unknown>[]
    )[1]!;
    (unknownProposal.measured_benefit as Record<string, unknown>).value = 0;
    expect(validateShellFixture(unknownZero)).toEqual({
      ok: false,
      label: FIXTURE_OPTIMIZATION_INVALID,
    });

    const absent = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete absent.optimization;
    const parsed = validateShellFixture(absent);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.optimization).toBeNull();
    }
  });

  it('fails closed on malformed fixtures and mismatched event identity', () => {
    expect(validateShellFixture(null)).toEqual({ ok: false, label: FIXTURE_INVALID });
    expect(validateShellFixture({ ...fixture, label: 'Live' })).toEqual({
      ok: false,
      label: FIXTURE_INVALID,
    });
    const clone = structuredClone(fixture);
    const badEvent = clone.scenarios[0]!.tasks[0]!.events[0]!;
    const mutated = {
      ...clone,
      scenarios: [
        {
          ...clone.scenarios[0]!,
          tasks: [
            { ...clone.scenarios[0]!.tasks[0]!, events: [{ ...badEvent, schema_version: 2 }] },
          ],
        },
        ...clone.scenarios.slice(1),
      ],
    };
    expect(validateShellFixture(mutated)).toEqual({ ok: false, label: FIXTURE_EVENT_INVALID });
    const crossProject = structuredClone(fixture);
    crossProject.scenarios[0]!.tasks[0]!.events[0]!.project_id = 'project-other';
    expect(validateShellFixture(crossProject)).toEqual({
      ok: false,
      label: FIXTURE_EVENT_INVALID,
    });
    const badApproval = structuredClone(fixture);
    badApproval.scenarios[1]!.pendingApproval!.state = 'approved' as 'pending';
    expect(validateShellFixture(badApproval)).toEqual({ ok: false, label: FIXTURE_INVALID });

    const unknownApprovalTask = structuredClone(fixture);
    unknownApprovalTask.scenarios[1]!.pendingApproval!.taskId = 'task-missing';
    expect(validateShellFixture(unknownApprovalTask)).toEqual({
      ok: false,
      label: FIXTURE_INVALID,
    });

    const unknownDependency = structuredClone(fixture);
    unknownDependency.scenarios[2]!.dependencies[0]!.toTaskId = 'task-missing';
    expect(validateShellFixture(unknownDependency)).toEqual({
      ok: false,
      label: FIXTURE_INVALID,
    });

    const negativeFileCount = structuredClone(fixture);
    negativeFileCount.scenarios[1]!.changedFiles[0]!.additions = -1;
    expect(validateShellFixture(negativeFileCount)).toEqual({
      ok: false,
      label: FIXTURE_INVALID,
    });
    const fractionalFileCount = structuredClone(fixture);
    fractionalFileCount.scenarios[1]!.changedFiles[0]!.deletions = 0.5;
    expect(validateShellFixture(fractionalFileCount)).toEqual({
      ok: false,
      label: FIXTURE_INVALID,
    });
    const missingDiffLine = structuredClone(fixture) as unknown as {
      scenarios: { changedFiles: Record<string, unknown>[] }[];
    };
    delete missingDiffLine.scenarios[1]!.changedFiles[0]!.removedLine;
    expect(validateShellFixture(missingDiffLine)).toEqual({
      ok: false,
      label: FIXTURE_INVALID,
    });
    const emptyDiffLine = structuredClone(fixture);
    emptyDiffLine.scenarios[1]!.changedFiles[0]!.addedLine = '';
    expect(validateShellFixture(emptyDiffLine)).toEqual({ ok: false, label: FIXTURE_INVALID });
    const controlDiffLine = structuredClone(fixture);
    controlDiffLine.scenarios[1]!.changedFiles[1]!.removedLine = 'expect(TTL)\n.toBe(60);';
    expect(validateShellFixture(controlDiffLine)).toEqual({ ok: false, label: FIXTURE_INVALID });
    const longDiffLine = structuredClone(fixture);
    longDiffLine.scenarios[1]!.changedFiles[0]!.addedLine = 'x'.repeat(FIXTURE_DIFF_LINE_MAX + 1);
    expect(validateShellFixture(longDiffLine)).toEqual({ ok: false, label: FIXTURE_INVALID });
  });

  it('validates the replay cursor key, retention probe and ordered task streams', () => {
    const missingKey = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete missingKey.replayCursorKey;
    expect(validateShellFixture(missingKey)).toEqual({ ok: false, label: FIXTURE_INVALID });
    const emptyKey = structuredClone(fixture);
    emptyKey.replayCursorKey = '';
    expect(validateShellFixture(emptyKey)).toEqual({ ok: false, label: FIXTURE_INVALID });

    const badProbeFloor = structuredClone(fixture);
    badProbeFloor.retentionProbe.retentionFloor = 1;
    expect(validateShellFixture(badProbeFloor)).toEqual({ ok: false, label: FIXTURE_INVALID });
    const missingProbe = structuredClone(fixture) as unknown as Record<string, unknown>;
    delete missingProbe.retentionProbe;
    expect(validateShellFixture(missingProbe)).toEqual({ ok: false, label: FIXTURE_INVALID });
    const probeBelowFloor = structuredClone(fixture);
    probeBelowFloor.retentionProbe.events[0]!.seq = 15;
    probeBelowFloor.retentionProbe.retentionFloor = 16;
    expect(validateShellFixture(probeBelowFloor)).toEqual({
      ok: false,
      label: FIXTURE_EVENT_INVALID,
    });
    const duplicateProbeSeq = structuredClone(fixture);
    duplicateProbeSeq.retentionProbe.events[1]!.seq = 16;
    expect(validateShellFixture(duplicateProbeSeq)).toEqual({
      ok: false,
      label: FIXTURE_EVENT_INVALID,
    });

    const duplicateTaskSeq = structuredClone(fixture);
    duplicateTaskSeq.scenarios[0]!.tasks[0]!.events[1]!.seq = 1;
    expect(validateShellFixture(duplicateTaskSeq)).toEqual({
      ok: false,
      label: FIXTURE_EVENT_INVALID,
    });
    const unorderedTaskSeq = structuredClone(fixture);
    unorderedTaskSeq.scenarios[0]!.tasks[0]!.events = [
      unorderedTaskSeq.scenarios[0]!.tasks[0]!.events[1]!,
      unorderedTaskSeq.scenarios[0]!.tasks[0]!.events[0]!,
    ];
    expect(validateShellFixture(unorderedTaskSeq)).toEqual({
      ok: false,
      label: FIXTURE_EVENT_INVALID,
    });
    const badTaskFloor = structuredClone(fixture);
    badTaskFloor.scenarios[0]!.tasks[0]!.retentionFloor = 0;
    expect(validateShellFixture(badTaskFloor)).toEqual({ ok: false, label: FIXTURE_INVALID });
    const floorAboveEvents = structuredClone(fixture);
    floorAboveEvents.scenarios[0]!.tasks[0]!.retentionFloor = 5;
    expect(validateShellFixture(floorAboveEvents)).toEqual({
      ok: false,
      label: FIXTURE_EVENT_INVALID,
    });
    const emptyProbeEvents = structuredClone(fixture);
    emptyProbeEvents.retentionProbe.events = [];
    expect(validateShellFixture(emptyProbeEvents)).toEqual({
      ok: false,
      label: FIXTURE_INVALID,
    });
    const validTaskFloor = structuredClone(fixture);
    validTaskFloor.scenarios[0]!.tasks[0]!.retentionFloor = 1;
    const parsed = validateShellFixture(validTaskFloor);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.scenarios[0]!.tasks[0]!.retentionFloor).toBe(1);
      expect(parsed.value.scenarios[0]!.tasks[0]!.events.length).toBeGreaterThan(0);
    }
  });

  it('fails closed on a malformed eta_updated event and a malformed known reset', () => {
    const etaTask = (candidate: typeof fixture) => candidate.scenarios[3]!.tasks[0]!;
    const tampered = structuredClone(fixture);
    const etaEvent = etaTask(tampered).events.find((event) => event.type === 'eta_updated')!;
    etaEvent.payload.rounded_estimated_at = (etaEvent.payload.rounded_estimated_at as number) + 60;
    expect(validateShellFixture(tampered)).toEqual({ ok: false, label: FIXTURE_ETA_INVALID });

    const extraKey = structuredClone(fixture);
    etaTask(extraKey).events.find((event) => event.type === 'eta_updated')!.payload.reasoning =
      'hidden-reasoning-marker-must-not-render';
    expect(validateShellFixture(extraKey)).toEqual({ ok: false, label: FIXTURE_ETA_INVALID });

    const negativeReset = structuredClone(fixture);
    negativeReset.scenarios[3]!.tasks[2]!.nextEligibleAt = -1;
    expect(validateShellFixture(negativeReset)).toEqual({ ok: false, label: FIXTURE_INVALID });

    const fractionalReset = structuredClone(fixture);
    fractionalReset.scenarios[3]!.tasks[2]!.nextEligibleAt = 1.5;
    expect(validateShellFixture(fractionalReset)).toEqual({ ok: false, label: FIXTURE_INVALID });

    const valid = validateShellFixture(fixture);
    expect(valid.ok).toBe(true);
    if (valid.ok) {
      expect(valid.value.scenarios[3]!.tasks[2]!.nextEligibleAt).toBe(1_768_009_017);
      expect(valid.value.scenarios[0]!.tasks[0]!.nextEligibleAt).toBeNull();
    }
  });

  it('validates recorded fixture agent assignments and normalizes an absent list', () => {
    const valid = validateShellFixture(fixture);
    expect(valid.ok).toBe(true);
    if (valid.ok) {
      expect(valid.value.scenarios.map((scenario) => scenario.agents.length)).toEqual([0, 0, 2, 0]);
      expect(valid.value.scenarios[2]!.agents).toEqual([
        { id: 'agent-builder', name: 'Builder', taskIds: ['task-goal-build'] },
        { id: 'agent-verifier', name: 'Verifier', taskIds: ['task-goal-verify'] },
      ]);
    }
    const absent = structuredClone(fixture) as unknown as {
      scenarios: Record<string, unknown>[];
    };
    delete absent.scenarios[2]!.agents;
    const parsedAbsent = validateShellFixture(absent);
    expect(parsedAbsent.ok).toBe(true);
    if (parsedAbsent.ok) {
      expect(parsedAbsent.value.scenarios[2]!.agents).toEqual([]);
    }

    const invalid = (mutate: (agents: Record<string, unknown>[]) => void) => {
      const clone = structuredClone(fixture);
      const agents = clone.scenarios[2]!.agents as unknown as Record<string, unknown>[];
      mutate(agents);
      expect(validateShellFixture(clone)).toEqual({ ok: false, label: FIXTURE_INVALID });
    };

    const nonArray = structuredClone(fixture) as unknown as {
      scenarios: Record<string, unknown>[];
    };
    nonArray.scenarios[2]!.agents = 'agent-builder';
    expect(validateShellFixture(nonArray)).toEqual({ ok: false, label: FIXTURE_INVALID });
    const nullAgents = structuredClone(fixture) as unknown as {
      scenarios: Record<string, unknown>[];
    };
    nullAgents.scenarios[2]!.agents = null;
    expect(validateShellFixture(nullAgents)).toEqual({ ok: false, label: FIXTURE_INVALID });

    const duplicateTaskIds = structuredClone(fixture);
    duplicateTaskIds.scenarios[2]!.tasks[1] = structuredClone(
      duplicateTaskIds.scenarios[2]!.tasks[0]!,
    );
    expect(validateShellFixture(duplicateTaskIds)).toEqual({
      ok: false,
      label: FIXTURE_INVALID,
    });

    invalid((agents) => {
      agents[0]!.extra = true;
    });
    invalid((agents) => {
      delete agents[0]!.name;
    });
    invalid((agents) => {
      agents[0]!.id = '';
    });
    invalid((agents) => {
      agents[0]!.id = 'a'.repeat(65);
    });
    invalid((agents) => {
      agents[0]!.name = 'n'.repeat(121);
    });
    invalid((agents) => {
      agents[0]!.name = 'Bad\nname';
    });
    invalid((agents) => {
      agents[0]!.name = 'Bad\u0085name';
    });
    invalid((agents) => {
      agents[1]!.id = agents[0]!.id;
    });
    invalid((agents) => {
      agents[0]!.taskIds = [];
    });
    invalid((agents) => {
      agents[0]!.taskIds = ['task-goal-build', 'task-goal-build'];
    });
    invalid((agents) => {
      agents[0]!.taskIds = ['task-missing'];
    });
    invalid((agents) => {
      agents[0]!.taskIds = ['task-goal-build', 7];
    });
    invalid((agents) => {
      agents[1]!.taskIds = ['task-goal-build'];
    });
    const boundary = structuredClone(fixture);
    boundary.scenarios[2]!.agents[0]!.name = 'n'.repeat(120);
    expect(validateShellFixture(boundary).ok).toBe(true);
  });

  it('validates optional recorded office slots fail-closed', () => {
    const parsed = validateShellFixture(fixture);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.scenarios.map((scenario) => scenario.officeSlots.length)).toEqual([
        0, 0, 2, 0,
      ]);
      expect(parsed.value.scenarios[2]!.officeSlots).toEqual([
        {
          taskId: 'task-goal-build',
          slot: 'slot-check',
          state: 'verified',
          startedAt: 1_768_000_540,
          finishedAt: 1_768_000_720,
          receipts: 1,
        },
        {
          taskId: 'task-goal-verify',
          slot: 'slot-audit',
          state: 'started',
          startedAt: 1_768_000_840,
          finishedAt: null,
          receipts: 0,
        },
      ]);
    }
    const absent = structuredClone(fixture) as unknown as {
      scenarios: Record<string, unknown>[];
    };
    delete absent.scenarios[2]!.officeSlots;
    const parsedAbsent = validateShellFixture(absent);
    expect(parsedAbsent.ok).toBe(true);
    if (parsedAbsent.ok) {
      expect(parsedAbsent.value.scenarios[2]!.officeSlots).toEqual([]);
    }

    const invalid = (mutate: (slots: Record<string, unknown>[]) => void) => {
      const clone = structuredClone(fixture);
      const slots = clone.scenarios[2]!.officeSlots as unknown as Record<string, unknown>[];
      mutate(slots);
      expect(validateShellFixture(clone)).toEqual({ ok: false, label: FIXTURE_INVALID });
    };

    const nonArray = structuredClone(fixture) as unknown as {
      scenarios: Record<string, unknown>[];
    };
    nonArray.scenarios[2]!.officeSlots = 'slot-check';
    expect(validateShellFixture(nonArray)).toEqual({ ok: false, label: FIXTURE_INVALID });
    const nullSlots = structuredClone(fixture) as unknown as {
      scenarios: Record<string, unknown>[];
    };
    nullSlots.scenarios[2]!.officeSlots = null;
    expect(validateShellFixture(nullSlots)).toEqual({ ok: false, label: FIXTURE_INVALID });

    invalid((slots) => {
      slots[0]!.extra = true;
    });
    invalid((slots) => {
      delete slots[0]!.receipts;
    });
    invalid((slots) => {
      slots[0]!.taskId = 'task-missing';
    });
    invalid((slots) => {
      slots[0]!.taskId = '';
    });
    invalid((slots) => {
      slots[0]!.taskId = 'bad task';
    });
    invalid((slots) => {
      slots[0]!.taskId = 't'.repeat(65);
    });
    invalid((slots) => {
      slots[1]!.slot = 'bad slot';
    });
    invalid((slots) => {
      slots[1]!.slot = slots[0]!.slot;
      slots[1]!.taskId = slots[0]!.taskId;
    });
    invalid((slots) => {
      slots[0]!.state = 'invented';
    });
    invalid((slots) => {
      slots[0]!.startedAt = -1;
    });
    invalid((slots) => {
      slots[0]!.startedAt = 1.5;
    });
    invalid((slots) => {
      slots[0]!.startedAt = '100';
    });
    invalid((slots) => {
      slots[0]!.receipts = 17;
    });
    invalid((slots) => {
      slots[0]!.receipts = -1;
    });
    invalid((slots) => {
      slots[0]!.receipts = 1.5;
    });
    invalid((slots) => {
      slots[1]!.finishedAt = 1_768_000_900;
    });
    invalid((slots) => {
      slots[0]!.finishedAt = null;
    });
    invalid((slots) => {
      slots[0]!.finishedAt = 1_768_000_500;
    });
    invalid((slots) => {
      for (let index = 0; index < 65; index += 1) {
        slots.push({
          taskId: 'task-goal-build',
          slot: `slot-${index}`,
          state: 'started',
          startedAt: 100,
          finishedAt: null,
          receipts: 0,
        });
      }
    });
    const boundary = structuredClone(fixture);
    boundary.scenarios[2]!.officeSlots[0]!.receipts = 16;
    expect(validateShellFixture(boundary).ok).toBe(true);
  });
});
