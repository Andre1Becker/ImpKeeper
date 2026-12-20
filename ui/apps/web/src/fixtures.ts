import type {
  EventEnvelope,
  EventType,
  KnowledgeReadModel,
  ShellFixture,
} from '@synapbench/design-system';
import { EVENT_SCHEMA_VERSION, SIMULATION_LABEL } from '@synapbench/design-system';

const PROJECT_ID = 'project-tidepool';
const BRANCH = 'main';
const BASE_TIME = 1_768_000_000;
export const SIMULATION_CURSOR_KEY = 'Local simulation replay cursor fixture key; not a credential';

function event(
  seq: number,
  taskId: string,
  type: EventType,
  payload: Record<string, unknown>,
  stateVersion: number,
): EventEnvelope {
  return {
    seq,
    project_id: PROJECT_ID,
    task_id: taskId,
    type,
    payload,
    state_version: stateVersion,
    created_at: BASE_TIME + seq * 60,
    schema_version: EVENT_SCHEMA_VERSION,
  };
}

interface EtaDeadlineValues {
  estimatedAt: number;
  roundedEstimatedAt: number;
  remainingSeconds: number;
  coarseStage: string;
  agentHint?: { seconds: number; model: string; attempt: number };
  scope?: 'task' | 'attempt';
  scopeRef?: string;
}

/**
 * Recorded `eta_updated` payload with every key of the WP05 ETA contract.
 * All numbers are literal fixture values (computed_at is the envelope time);
 * the fixture validator re-checks grid rounding, remaining time and stage.
 */
function etaDeadline(
  seq: number,
  taskId: string,
  values: EtaDeadlineValues,
  stateVersion: number,
): EventEnvelope {
  return event(
    seq,
    taskId,
    'eta_updated',
    {
      scope: values.scope ?? 'task',
      scope_ref: values.scopeRef ?? '',
      source: 'deadline',
      computed_at: BASE_TIME + seq * 60,
      estimated_at: values.estimatedAt,
      rounded_estimated_at: values.roundedEstimatedAt,
      remaining_seconds: values.remainingSeconds,
      earliest_at: null,
      latest_at: values.estimatedAt,
      coarse_stage: values.coarseStage,
      agent_estimate_seconds: values.agentHint?.seconds ?? null,
      agent_model: values.agentHint?.model ?? null,
      agent_attempt: values.agentHint?.attempt ?? null,
      sample_size: null,
    },
    stateVersion,
  );
}

/** An `unknown` ETA event: no clock time, window, remaining time or stage. */
function etaUnknown(seq: number, taskId: string, stateVersion: number): EventEnvelope {
  return event(
    seq,
    taskId,
    'eta_updated',
    {
      scope: 'task',
      scope_ref: '',
      source: 'unknown',
      computed_at: BASE_TIME + seq * 60,
      estimated_at: null,
      rounded_estimated_at: null,
      remaining_seconds: null,
      earliest_at: null,
      latest_at: null,
      coarse_stage: 'unknown',
      agent_estimate_seconds: null,
      agent_model: null,
      agent_attempt: null,
      sample_size: null,
    },
    stateVersion,
  );
}

/**
 * Fixture-only WP12 scenarios. The `reasoning` markers below are deliberate
 * negative probes: the shell whitelists payload fields and must never render
 * hidden reasoning, even when a fixture payload contains it.
 */
const hiddenReasoningMarker = 'hidden-reasoning-marker-must-not-render';

const knowledge: KnowledgeReadModel = {
  schema_version: 1,
  project_id: PROJECT_ID,
  freshness: { status: 'stale', checked_at: BASE_TIME + 540 },
  active_scope: { branch: BRANCH, worktree: 'default' },
  scopes: [
    {
      branch: 'feature/tide-archive',
      worktree: 'archive',
      revision: '9d41c2a',
      updated_at: BASE_TIME + 480,
      entry_count: 4,
      file_count: 4,
      symbol_count: 0,
      exclusion_count: 2,
    },
    {
      branch: BRANCH,
      worktree: 'default',
      revision: 'abc1234',
      updated_at: BASE_TIME + 420,
      entry_count: 14,
      file_count: 9,
      symbol_count: 5,
      exclusion_count: 4,
    },
  ],
  entries: [
    {
      knowledge_id: 'kn-archive-note',
      layer: 'retained_artifact',
      scope_id: 'project:project-tidepool',
      origin: 'inferred',
      memory_kind: 'fact',
      title: 'Archive note 2026-12',
      verification: 'unverified',
      confidence_percent: 55,
      sensitivity: 'public',
      retention: 'project',
      revision: 1,
      sources: [{ path: 'docs/notes.md', revision: 'abc1234' }],
      flags: ['weak_provenance'],
      quarantined: false,
      user_authored: false,
    },
    {
      knowledge_id: 'kn-build-convention',
      layer: 'project_knowledge',
      scope_id: 'project:project-tidepool',
      origin: 'explicit',
      memory_kind: 'convention',
      title: 'Run cargo fmt before commits',
      verification: 'verified',
      confidence_percent: 95,
      sensitivity: 'internal',
      retention: 'persistent',
      revision: 3,
      sources: [{ path: 'AGENTS.md', revision: 'abc1234' }],
      flags: [],
      quarantined: false,
      user_authored: true,
    },
    {
      knowledge_id: 'kn-cache-lifetime',
      layer: 'project_knowledge',
      scope_id: 'project:project-tidepool',
      origin: 'explicit',
      memory_kind: 'fact',
      title: 'Cache lifetime',
      verification: 'verified',
      confidence_percent: 80,
      sensitivity: 'internal',
      retention: 'project',
      revision: 2,
      sources: [{ path: 'src/config.js', revision: 'abc1234' }],
      flags: ['conflict'],
      quarantined: false,
      user_authored: false,
    },
    {
      knowledge_id: 'kn-deploy-procedure',
      layer: 'project_knowledge',
      scope_id: 'project:project-tidepool',
      origin: 'explicit',
      memory_kind: 'procedure',
      title: 'Deploy tide worker',
      verification: 'stale',
      confidence_percent: 70,
      sensitivity: 'internal',
      retention: 'project',
      revision: 2,
      sources: [],
      flags: ['stale_fact', 'weak_provenance'],
      quarantined: false,
      user_authored: true,
    },
    {
      knowledge_id: 'kn-env-secret',
      layer: 'retained_task_state',
      scope_id: 'task:task-coding-ttl',
      origin: 'inferred',
      memory_kind: 'fact',
      title: 'Deployment credential reference',
      verification: 'unverified',
      confidence_percent: 60,
      sensitivity: 'sensitive',
      retention: 'task',
      revision: 1,
      sources: [{ path: 'secrets/local.pem', revision: 'abc1234' }],
      flags: [],
      quarantined: false,
      user_authored: false,
    },
    {
      knowledge_id: 'kn-global-misplaced',
      layer: 'global_memory',
      scope_id: 'project:project-tidepool',
      origin: 'inferred',
      memory_kind: 'fact',
      title: 'Misplaced global memory row',
      verification: 'contradicted',
      confidence_percent: 35,
      sensitivity: 'restricted',
      retention: 'persistent',
      revision: 1,
      sources: [],
      flags: ['unresolved_contradiction'],
      quarantined: true,
      user_authored: false,
    },
    {
      knowledge_id: 'kn-mismatch-rule',
      layer: 'project_knowledge',
      scope_id: 'project:project-tidepool',
      origin: 'inferred',
      memory_kind: 'fact',
      title: 'Legacy cache rule',
      verification: 'contradicted',
      confidence_percent: 40,
      sensitivity: 'internal',
      retention: 'project',
      revision: 1,
      sources: [],
      flags: ['weak_provenance', 'unresolved_contradiction'],
      quarantined: false,
      user_authored: false,
    },
    {
      knowledge_id: 'kn-temp-instruction',
      layer: 'temporary_session_context',
      scope_id: 'session:summer-1',
      origin: 'explicit',
      memory_kind: 'temporary_instruction',
      title: 'Focus on tide table tests',
      verification: 'unverified',
      confidence_percent: 50,
      sensitivity: 'internal',
      retention: 'session',
      revision: 1,
      sources: [],
      flags: ['weak_provenance'],
      quarantined: false,
      user_authored: false,
    },
  ],
  preferences: [
    {
      preference_id: 'pref-cache-utc',
      origin: 'explicit',
      explicit: true,
      text: 'Prefer tide readings in UTC in summaries.',
      repetitions: 4,
      status: 'pending_global_promotion',
    },
    {
      preference_id: 'pref-no-inline-diff',
      origin: 'explicit',
      explicit: true,
      text: 'Do not paste full diffs into chat.',
      repetitions: 5,
      status: 'ignored',
    },
    {
      preference_id: 'pref-tests-first',
      origin: 'inferred',
      explicit: false,
      text: 'Run tests before formatting the patch.',
      repetitions: 2,
      status: 'saved_for_project',
    },
  ],
  exclusions: [
    { path: '.env', reason: 'sensitive' },
    { path: 'dist/', reason: 'generated' },
    { path: 'node_modules/', reason: 'dependency' },
    { path: 'secrets/local.pem', reason: 'sensitive' },
  ],
};

export const fixture: ShellFixture = {
  label: SIMULATION_LABEL,
  projectId: PROJECT_ID,
  projectName: 'Tidepool',
  branch: BRANCH,
  replayCursorKey: SIMULATION_CURSOR_KEY,
  retentionProbe: {
    taskId: 'task-replay-retained',
    retentionFloor: 16,
    events: [
      event(16, 'task-replay-retained', 'task_created', { title: 'Retained replay probe' }, 1),
      event(17, 'task-replay-retained', 'checkpoint_saved', { step: 'retained probe step' }, 2),
    ],
  },
  knowledge,
  scenarios: [
    {
      id: 'question',
      kicker: 'Simple question',
      title: 'Cache lifetime',
      tasks: [
        {
          id: 'task-cache-question',
          title: 'Read cache lifetime',
          status: 'completed',
          waitReason: null,
          retentionFloor: null,
          nextEligibleAt: null,
          messages: [
            {
              role: 'user',
              text: 'What cache lifetime is configured in src/config.js?',
            },
            {
              role: 'assistant',
              text: 'The fixture configuration sets a 60-second cache lifetime in src/config.js. This answer is recorded fixture text, not a live model response.',
            },
          ],
          events: [
            event(1, 'task-cache-question', 'task_created', { title: 'Read cache lifetime' }, 1),
            event(
              2,
              'task-cache-question',
              'task_status_changed',
              {
                status: 'running',
                to: 'running',
                reasoning: hiddenReasoningMarker,
                reasoning_content: hiddenReasoningMarker,
              },
              2,
            ),
            event(3, 'task-cache-question', 'checkpoint_saved', { step: 'read config' }, 3),
            event(
              4,
              'task-cache-question',
              'task_status_changed',
              { status: 'completed', to: 'completed' },
              4,
            ),
          ],
        },
      ],
      pendingApproval: null,
      changedFiles: [],
      dependencies: [],
      agents: [],
      officeSlots: [],
    },
    {
      id: 'coding',
      kicker: 'Multi-file coding task',
      title: 'Keep tide readings fresh',
      tasks: [
        {
          id: 'task-coding-ttl',
          title: 'Shorten cache lifetime',
          status: 'waiting_for_approval',
          waitReason: 'approval',
          retentionFloor: null,
          nextEligibleAt: null,
          messages: [
            {
              role: 'user',
              text: 'Shorten the cache lifetime to 30 seconds. Update the test and show me the patch before writing.',
            },
            {
              role: 'assistant',
              text: 'Prepared two proposed edits in the fixture snapshot: src/config.js and test/cache.js. Nothing is written until a real WP13 approval exists.',
            },
          ],
          events: [
            event(5, 'task-coding-ttl', 'task_created', { title: 'Shorten cache lifetime' }, 1),
            event(
              6,
              'task-coding-ttl',
              'task_status_changed',
              { status: 'running', to: 'running', reasoning: hiddenReasoningMarker },
              2,
            ),
            event(7, 'task-coding-ttl', 'checkpoint_saved', { step: 'prepare patch' }, 3),
            event(
              8,
              'task-coding-ttl',
              'task_status_changed',
              {
                status: 'waiting_for_approval',
                to: 'waiting_for_approval',
                wait_reason: 'approval',
              },
              4,
            ),
          ],
        },
      ],
      pendingApproval: {
        id: 'approval-fixture-1',
        taskId: 'task-coding-ttl',
        summary: 'Fixture request: apply the proposed patch to src/config.js and test/cache.js.',
        state: 'pending',
      },
      changedFiles: [
        { path: 'src/config.js', additions: 1, deletions: 1 },
        { path: 'test/cache.js', additions: 1, deletions: 1 },
      ],
      dependencies: [],
      agents: [],
      officeSlots: [],
    },
    {
      id: 'goal',
      kicker: 'Multi-agent goal',
      title: 'Verify the cache change',
      tasks: [
        {
          id: 'task-goal-build',
          title: 'Prepare patch snapshot',
          status: 'completed',
          waitReason: null,
          retentionFloor: null,
          nextEligibleAt: null,
          messages: [
            {
              role: 'user',
              text: 'Prepare the patch and have a second agent check the new lifetime independently.',
            },
            {
              role: 'assistant',
              text: 'Builder finished the fixture patch snapshot. Verifier stays blocked until its dependency is satisfied.',
            },
          ],
          events: [
            event(9, 'task-goal-build', 'task_created', { title: 'Prepare patch snapshot' }, 1),
            event(
              10,
              'task-goal-build',
              'task_status_changed',
              { status: 'running', to: 'running' },
              2,
            ),
            event(11, 'task-goal-build', 'checkpoint_saved', { step: 'patch snapshot ready' }, 3),
            event(
              12,
              'task-goal-build',
              'task_status_changed',
              { status: 'completed', to: 'completed' },
              4,
            ),
          ],
        },
        {
          id: 'task-goal-verify',
          title: 'Independent verification',
          status: 'blocked',
          waitReason: 'dependency',
          retentionFloor: null,
          nextEligibleAt: null,
          messages: [
            {
              role: 'user',
              text: 'Run the independent verification once the patch snapshot is available.',
            },
            {
              role: 'assistant',
              text: 'The verifier is blocked by the recorded dependency on task-goal-build in this fixture.',
            },
          ],
          events: [
            event(13, 'task-goal-verify', 'task_created', { title: 'Independent verification' }, 1),
            event(
              14,
              'task-goal-verify',
              'task_status_changed',
              { status: 'blocked', to: 'blocked', wait_reason: 'dependency' },
              2,
            ),
          ],
        },
      ],
      pendingApproval: null,
      changedFiles: [],
      dependencies: [
        { fromTaskId: 'task-goal-build', toTaskId: 'task-goal-verify', satisfied: false },
      ],
      agents: [
        { id: 'agent-builder', name: 'Builder', taskIds: ['task-goal-build'] },
        { id: 'agent-verifier', name: 'Verifier', taskIds: ['task-goal-verify'] },
      ],
      officeSlots: [
        {
          taskId: 'task-goal-build',
          slot: 'slot-check',
          state: 'verified',
          startedAt: BASE_TIME + 9 * 60,
          finishedAt: BASE_TIME + 12 * 60,
          receipts: 1,
        },
        {
          taskId: 'task-goal-verify',
          slot: 'slot-audit',
          state: 'started',
          startedAt: BASE_TIME + 14 * 60,
          finishedAt: null,
          receipts: 0,
        },
      ],
    },
    {
      id: 'eta',
      kicker: 'Estimated completion',
      title: 'Recorded ETA values',
      tasks: [
        {
          id: 'task-eta-deadline',
          title: 'Migrate tide archive',
          status: 'running',
          waitReason: null,
          retentionFloor: null,
          nextEligibleAt: null,
          messages: [
            {
              role: 'user',
              text: 'Migrate the tide archive to the new layout before the configured deadline.',
            },
            {
              role: 'assistant',
              text: 'The migration is running in this fixture. The estimate is a recorded deadline value, not a model prediction.',
            },
          ],
          events: [
            event(18, 'task-eta-deadline', 'task_created', { title: 'Migrate tide archive' }, 1),
            event(
              19,
              'task-eta-deadline',
              'task_status_changed',
              { status: 'running', to: 'running' },
              2,
            ),
            etaDeadline(
              20,
              'task-eta-deadline',
              {
                estimatedAt: 1_768_006_100,
                roundedEstimatedAt: 1_768_006_200,
                remainingSeconds: 4_900,
                coarseStage: 'under_4_hours',
              },
              2,
            ),
            etaDeadline(
              21,
              'task-eta-deadline',
              {
                estimatedAt: 1_768_009_900,
                roundedEstimatedAt: 1_768_009_800,
                remainingSeconds: 8_640,
                coarseStage: 'under_4_hours',
                scope: 'attempt',
                scopeRef: '1',
              },
              2,
            ),
            event(
              22,
              'task-eta-deadline',
              'checkpoint_saved',
              {
                step: 'copy archive part 1',
                reasoning: hiddenReasoningMarker,
                reasoning_content: hiddenReasoningMarker,
              },
              3,
            ),
            etaDeadline(
              23,
              'task-eta-deadline',
              {
                estimatedAt: 1_768_005_530,
                roundedEstimatedAt: 1_768_005_600,
                remainingSeconds: 4_150,
                coarseStage: 'under_4_hours',
                agentHint: { seconds: 1_500, model: 'fixture-model:1', attempt: 1 },
              },
              3,
            ),
          ],
        },
        {
          id: 'task-eta-unknown',
          title: 'Index archive notes',
          status: 'running',
          waitReason: null,
          retentionFloor: null,
          nextEligibleAt: null,
          messages: [
            { role: 'user', text: 'Index the archive notes. No deadline or time budget is set.' },
            {
              role: 'assistant',
              text: 'Without a recorded basis the estimate stays unknown in this fixture.',
            },
          ],
          events: [
            event(24, 'task-eta-unknown', 'task_created', { title: 'Index archive notes' }, 1),
            event(
              25,
              'task-eta-unknown',
              'task_status_changed',
              { status: 'running', to: 'running', reasoning: hiddenReasoningMarker },
              2,
            ),
          ],
        },
        {
          id: 'task-eta-quota',
          title: 'Sync tide stations',
          status: 'waiting_for_quota',
          waitReason: 'quota',
          retentionFloor: null,
          nextEligibleAt: 1_768_009_017,
          messages: [
            { role: 'user', text: 'Sync all tide stations once the quota allows it.' },
            {
              role: 'assistant',
              text: 'The task waits for quota in this fixture; the recorded reset is shown separately from any estimate.',
            },
          ],
          events: [
            event(26, 'task-eta-quota', 'task_created', { title: 'Sync tide stations' }, 1),
            event(
              27,
              'task-eta-quota',
              'task_status_changed',
              { status: 'running', to: 'running' },
              2,
            ),
            etaDeadline(
              28,
              'task-eta-quota',
              {
                estimatedAt: 1_768_008_000,
                roundedEstimatedAt: 1_768_008_000,
                remainingSeconds: 6_320,
                coarseStage: 'under_4_hours',
              },
              2,
            ),
            event(
              29,
              'task-eta-quota',
              'task_status_changed',
              { status: 'waiting_for_quota', to: 'waiting_for_quota', wait_reason: 'quota' },
              3,
            ),
            etaUnknown(30, 'task-eta-quota', 3),
          ],
        },
        {
          id: 'task-eta-resumed',
          title: 'Rebuild search index',
          status: 'running',
          waitReason: null,
          retentionFloor: null,
          nextEligibleAt: null,
          messages: [
            { role: 'user', text: 'Rebuild the search index.' },
            {
              role: 'assistant',
              text: 'The task was paused and resumed in this fixture; the estimate was computed anew after the resume.',
            },
          ],
          events: [
            event(31, 'task-eta-resumed', 'task_created', { title: 'Rebuild search index' }, 1),
            event(
              32,
              'task-eta-resumed',
              'task_status_changed',
              { status: 'running', to: 'running' },
              2,
            ),
            etaDeadline(
              33,
              'task-eta-resumed',
              {
                estimatedAt: 1_768_005_000,
                roundedEstimatedAt: 1_768_005_000,
                remainingSeconds: 3_020,
                coarseStage: 'under_1_hour',
              },
              2,
            ),
            event(
              34,
              'task-eta-resumed',
              'task_status_changed',
              { status: 'paused', to: 'paused' },
              3,
            ),
            etaUnknown(35, 'task-eta-resumed', 3),
            event(
              36,
              'task-eta-resumed',
              'task_status_changed',
              { status: 'running', to: 'running' },
              4,
            ),
            etaDeadline(
              37,
              'task-eta-resumed',
              {
                estimatedAt: 1_768_006_300,
                roundedEstimatedAt: 1_768_006_200,
                remainingSeconds: 4_080,
                coarseStage: 'under_4_hours',
              },
              4,
            ),
          ],
        },
        {
          id: 'task-eta-paused',
          title: 'Archive old logs',
          status: 'paused',
          waitReason: null,
          retentionFloor: null,
          nextEligibleAt: null,
          messages: [
            { role: 'user', text: 'Archive the old logs, then pause until I review them.' },
            {
              role: 'assistant',
              text: 'The task is paused in this fixture, so no estimate is shown.',
            },
          ],
          events: [
            event(38, 'task-eta-paused', 'task_created', { title: 'Archive old logs' }, 1),
            event(
              39,
              'task-eta-paused',
              'task_status_changed',
              { status: 'running', to: 'running' },
              2,
            ),
            etaDeadline(
              40,
              'task-eta-paused',
              {
                estimatedAt: 1_768_004_200,
                roundedEstimatedAt: 1_768_004_100,
                remainingSeconds: 1_800,
                coarseStage: 'under_1_hour',
              },
              2,
            ),
            event(
              41,
              'task-eta-paused',
              'task_status_changed',
              { status: 'paused', to: 'paused' },
              3,
            ),
            etaUnknown(42, 'task-eta-paused', 3),
          ],
        },
      ],
      pendingApproval: null,
      changedFiles: [],
      dependencies: [],
      agents: [],
      officeSlots: [],
    },
  ],
};

export { hiddenReasoningMarker };
