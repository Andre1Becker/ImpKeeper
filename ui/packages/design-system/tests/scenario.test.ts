import { describe, expect, it } from 'vitest';
import {
  chunkIntervalMs,
  CODING_APPROVED_STATUS_LABEL,
  CODING_DENIED_STATUS_LABEL,
  CODING_SIM_OUTCOME_LABELS,
  codingOutcomeLabel,
  GOAL_COMPLETE_STATUS_LABEL,
  GOAL_GATE_LABELS,
  GOAL_PREREQUISITE_STATUS_LABEL,
  goalGateLabel,
  goalVerificationEnabled,
  initialScenarioSimState,
  nextCodingSimState,
  nextGoalSimState,
  QUESTION_CHUNK_INTERVAL_MS,
  QUESTION_STREAM_COMPLETE_LABEL,
  QUESTION_STREAM_STARTED_LABEL,
  resetScenarioSimState,
  scenarioAnswerChunks,
  scenarioSimToken,
  simulatedEditApplied,
} from '../src/scenario';

describe('scenario end state tokens', () => {
  it('starts with question ready, coding pending and goal blocked', () => {
    expect(initialScenarioSimState()).toEqual({
      question: 'ready',
      coding: 'pending',
      goal: 'blocked',
    });
    expect(initialScenarioSimState()).not.toBe(initialScenarioSimState());
  });

  it('exposes one fixed token per scenario and state', () => {
    const initial = initialScenarioSimState();
    expect(scenarioSimToken(initial, 'question')).toBe('question-ready');
    expect(scenarioSimToken({ ...initial, question: 'streaming' }, 'question')).toBe(
      'question-streaming',
    );
    expect(scenarioSimToken({ ...initial, question: 'answered' }, 'question')).toBe(
      'question-answered',
    );
    expect(scenarioSimToken(initial, 'coding')).toBe('coding-pending');
    expect(scenarioSimToken({ ...initial, coding: 'denied' }, 'coding')).toBe('coding-denied');
    expect(scenarioSimToken({ ...initial, coding: 'approved' }, 'coding')).toBe('coding-approved');
    expect(scenarioSimToken(initial, 'goal')).toBe('goal-blocked');
    expect(scenarioSimToken({ ...initial, goal: 'ready-to-verify' }, 'goal')).toBe(
      'goal-ready-to-verify',
    );
    expect(scenarioSimToken({ ...initial, goal: 'complete' }, 'goal')).toBe('goal-complete');
  });

  it('fails closed for invalid tokens, states and scenarios', () => {
    const initial = initialScenarioSimState();
    expect(scenarioSimToken({ ...initial, question: 'done' }, 'question')).toBeNull();
    expect(scenarioSimToken({ ...initial, coding: 'dismissed' }, 'coding')).toBeNull();
    expect(scenarioSimToken({ ...initial, goal: 'verified' }, 'goal')).toBeNull();
    expect(scenarioSimToken(initial, 'eta')).toBeNull();
    expect(scenarioSimToken(null, 'question')).toBeNull();
    expect(scenarioSimToken({ question: 'ready', coding: 'pending' }, 'coding')).toBeNull();
    expect(scenarioSimToken({ ...initial, extra: 'x' }, 'question')).toBeNull();
    expect(scenarioSimToken([initial], 'question')).toBeNull();
  });
});

describe('question answer stream chunks', () => {
  const answer =
    'The fixture configuration sets a 60-second cache lifetime in src/config.js. This answer is recorded fixture text, not a live model response.';

  it('splits the recorded answer into exactly three ordered chunks that join back to the text', () => {
    const chunks = scenarioAnswerChunks(answer);
    expect(chunks).not.toBeNull();
    expect(chunks).toHaveLength(3);
    expect(chunks!.every((chunk) => chunk.length > 0)).toBe(true);
    expect(chunks!.join(' ')).toBe(answer);
    expect(scenarioAnswerChunks(answer)).toEqual(chunks);
  });

  it('splits a minimal three-word text into its three words', () => {
    expect(scenarioAnswerChunks('one two three')).toEqual(['one', 'two', 'three']);
  });

  it('does not mutate the input and fails closed for unusable text', () => {
    const answerCopy = String(answer);
    scenarioAnswerChunks(answer);
    expect(answer).toBe(answerCopy);
    expect(scenarioAnswerChunks('')).toBeNull();
    expect(scenarioAnswerChunks('too short')).toBeNull();
    expect(scenarioAnswerChunks(' single')).toBeNull();
    expect(scenarioAnswerChunks('double  space word')).toBeNull();
    expect(scenarioAnswerChunks('trailing ')).toBeNull();
    expect(scenarioAnswerChunks(null)).toBeNull();
    expect(scenarioAnswerChunks(42)).toBeNull();
  });

  it('uses the recorded interval and reveals instantly under reduced motion', () => {
    expect(QUESTION_CHUNK_INTERVAL_MS).toBe(350);
    expect(chunkIntervalMs(false)).toBe(350);
    expect(chunkIntervalMs(true)).toBe(0);
    expect(chunkIntervalMs('true')).toBe(350);
    expect(chunkIntervalMs(null)).toBe(350);
  });

  it('keeps the fixed status announcement labels', () => {
    expect(QUESTION_STREAM_STARTED_LABEL).toContain('Answer started');
    expect(QUESTION_STREAM_COMPLETE_LABEL).toContain('Answer complete');
  });
});

describe('coding end state transitions', () => {
  it('treats dismiss as a no-decision no-op only while pending', () => {
    expect(nextCodingSimState('pending', 'dismiss')).toBe('pending');
    expect(nextCodingSimState('denied', 'dismiss')).toBeNull();
    expect(nextCodingSimState('approved', 'dismiss')).toBeNull();
  });

  it('accepts deny and approve only from pending and refuses a second decision', () => {
    expect(nextCodingSimState('pending', 'deny')).toBe('denied');
    expect(nextCodingSimState('pending', 'approve')).toBe('approved');
    expect(nextCodingSimState('denied', 'deny')).toBeNull();
    expect(nextCodingSimState('denied', 'approve')).toBeNull();
    expect(nextCodingSimState('approved', 'deny')).toBeNull();
    expect(nextCodingSimState('approved', 'approve')).toBeNull();
  });

  it('fails closed for unknown actions and states', () => {
    expect(nextCodingSimState('pending', 'accept')).toBeNull();
    expect(nextCodingSimState('pending', null)).toBeNull();
    expect(nextCodingSimState('dismissed', 'dismiss')).toBeNull();
    expect(nextCodingSimState(null, 'approve')).toBeNull();
  });

  it('advances the simulated edit only after approval', () => {
    const initial = initialScenarioSimState();
    expect(simulatedEditApplied(initial)).toBe(false);
    expect(simulatedEditApplied({ ...initial, coding: 'denied' })).toBe(false);
    expect(simulatedEditApplied({ ...initial, coding: 'approved' })).toBe(true);
    expect(scenarioSimToken({ ...initial, coding: 'approved' }, 'coding')).toBe('coding-approved');
    expect(simulatedEditApplied(null)).toBe(false);
    expect(simulatedEditApplied({ coded: 'approved' })).toBe(false);
  });

  it('maps each coding state to its fixed outcome label', () => {
    expect(codingOutcomeLabel('pending')).toBe(CODING_SIM_OUTCOME_LABELS.pending);
    expect(codingOutcomeLabel('denied')).toBe('Request denied. Both files are unchanged.');
    expect(codingOutcomeLabel('approved')).toBe(
      'Approved once. Both changes applied in the simulation.',
    );
    expect(codingOutcomeLabel('dismissed')).toBeNull();
    expect(CODING_DENIED_STATUS_LABEL).toContain('no files changed');
    expect(CODING_APPROVED_STATUS_LABEL).toContain('no files written');
  });
});

describe('goal end state transitions', () => {
  it('completes the prerequisite only while blocked and verifies only when ready', () => {
    expect(nextGoalSimState('blocked', 'complete-prerequisite')).toBe('ready-to-verify');
    expect(nextGoalSimState('blocked', 'verify')).toBeNull();
    expect(nextGoalSimState('ready-to-verify', 'complete-prerequisite')).toBeNull();
    expect(nextGoalSimState('ready-to-verify', 'verify')).toBe('complete');
    expect(nextGoalSimState('complete', 'complete-prerequisite')).toBeNull();
    expect(nextGoalSimState('complete', 'verify')).toBeNull();
  });

  it('fails closed for unknown actions and states', () => {
    expect(nextGoalSimState('blocked', 'finish')).toBeNull();
    expect(nextGoalSimState('verified', 'verify')).toBeNull();
    expect(nextGoalSimState(undefined, 'verify')).toBeNull();
  });

  it('enables verification only for the ready-to-verify state', () => {
    expect(goalVerificationEnabled('blocked')).toBe(false);
    expect(goalVerificationEnabled('ready-to-verify')).toBe(true);
    expect(goalVerificationEnabled('complete')).toBe(false);
    expect(goalVerificationEnabled('verified')).toBe(false);
  });

  it('maps each goal state to its fixed gate label', () => {
    expect(goalGateLabel('blocked')).toBe('Blocked by prerequisite');
    expect(goalGateLabel('ready-to-verify')).toBe('Ready to verify');
    expect(goalGateLabel('complete')).toBe('Goal complete');
    expect(goalGateLabel('verified')).toBeNull();
    expect(GOAL_GATE_LABELS.blocked).toBe('Blocked by prerequisite');
    expect(GOAL_PREREQUISITE_STATUS_LABEL).toContain('Prerequisite satisfied');
    expect(GOAL_COMPLETE_STATUS_LABEL).toContain('Goal complete');
  });
});

describe('scenario simulation reset', () => {
  it('resets only the requested scenario and returns a new state', () => {
    const changed = {
      question: 'answered' as const,
      coding: 'approved' as const,
      goal: 'complete' as const,
    };
    const resetQuestion = resetScenarioSimState(changed, 'question');
    expect(resetQuestion).toEqual({ ...changed, question: 'ready' });
    expect(resetQuestion).not.toBe(changed);
    expect(resetScenarioSimState(changed, 'coding')).toEqual({ ...changed, coding: 'pending' });
    expect(resetScenarioSimState(changed, 'goal')).toEqual({ ...changed, goal: 'blocked' });
    expect(changed).toEqual({ question: 'answered', coding: 'approved', goal: 'complete' });
  });

  it('fails closed for invalid states and scenarios', () => {
    const initial = initialScenarioSimState();
    expect(resetScenarioSimState(initial, 'eta')).toBeNull();
    expect(resetScenarioSimState({ ...initial, question: 'done' }, 'question')).toBeNull();
    expect(resetScenarioSimState(null, 'goal')).toBeNull();
  });
});
