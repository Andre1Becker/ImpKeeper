import type { EventEnvelope, EventType, ShellFixture } from '@synapbench/design-system';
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

/**
 * Fixture-only WP12 scenarios. The `reasoning` markers below are deliberate
 * negative probes: the shell whitelists payload fields and must never render
 * hidden reasoning, even when a fixture payload contains it.
 */
const hiddenReasoningMarker = 'hidden-reasoning-marker-must-not-render';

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
                reasoning: hiddenReasoningMarker,
                reasoning_content: hiddenReasoningMarker,
              },
              2,
            ),
            event(3, 'task-cache-question', 'checkpoint_saved', { step: 'read config' }, 3),
            event(4, 'task-cache-question', 'task_status_changed', { status: 'completed' }, 4),
          ],
        },
      ],
      pendingApproval: null,
      changedFiles: [],
      dependencies: [],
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
              { status: 'running', reasoning: hiddenReasoningMarker },
              2,
            ),
            event(7, 'task-coding-ttl', 'checkpoint_saved', { step: 'prepare patch' }, 3),
            event(
              8,
              'task-coding-ttl',
              'task_status_changed',
              { status: 'waiting_for_approval', wait_reason: 'approval' },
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
            event(10, 'task-goal-build', 'task_status_changed', { status: 'running' }, 2),
            event(11, 'task-goal-build', 'checkpoint_saved', { step: 'patch snapshot ready' }, 3),
            event(12, 'task-goal-build', 'task_status_changed', { status: 'completed' }, 4),
          ],
        },
        {
          id: 'task-goal-verify',
          title: 'Independent verification',
          status: 'blocked',
          waitReason: 'dependency',
          retentionFloor: null,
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
              { status: 'blocked', wait_reason: 'dependency' },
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
    },
  ],
};

export { hiddenReasoningMarker };
