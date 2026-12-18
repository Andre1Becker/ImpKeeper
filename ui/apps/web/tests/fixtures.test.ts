import { describe, expect, it } from 'vitest';
import {
  FIXTURE_EVENT_INVALID,
  FIXTURE_INVALID,
  validateShellFixture,
} from '@synapbench/design-system';
import { fixture } from '../src/fixtures';

describe('shared fixture validation', () => {
  it('accepts the shared app fixture', () => {
    const parsed = validateShellFixture(fixture);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.label).toBe('Local simulation');
      expect(parsed.value.scenarios.length).toBe(3);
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
  });
});
