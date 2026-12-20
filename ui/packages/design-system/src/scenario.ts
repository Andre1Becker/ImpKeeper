/**
 * Fixture-only scenario end states shared by the shell controls and tests.
 *
 * Every transition is pure, deterministic and fail-closed: an unknown state,
 * action or scenario returns `null` and changes nothing. These helpers are
 * presentation state only; they grant no authority, write no file and start
 * no task, provider, model or network call.
 */

export type QuestionSimPhase = 'ready' | 'streaming' | 'answered';
export type CodingSimPhase = 'pending' | 'denied' | 'approved';
export type GoalSimPhase = 'blocked' | 'ready-to-verify' | 'complete';
export type ScenarioSimId = 'question' | 'coding' | 'goal';
export type CodingSimAction = 'dismiss' | 'deny' | 'approve';
export type GoalSimAction = 'complete-prerequisite' | 'verify';

export interface ScenarioSimState {
  question: QuestionSimPhase;
  coding: CodingSimPhase;
  goal: GoalSimPhase;
}

export const QUESTION_CHUNK_INTERVAL_MS = 350;

export const QUESTION_STREAM_STARTED_LABEL = 'Answer started (simulation)';
export const QUESTION_STREAM_COMPLETE_LABEL = 'Answer complete (simulation)';
export const CODING_DENIED_STATUS_LABEL = 'Request denied (simulation): no files changed';
export const CODING_APPROVED_STATUS_LABEL = 'Simulated edit applied: no files written';
export const GOAL_PREREQUISITE_STATUS_LABEL = 'Prerequisite satisfied (simulation)';
export const GOAL_COMPLETE_STATUS_LABEL = 'Goal complete (simulation)';

export const CODING_SIM_OUTCOME_LABELS: Record<CodingSimPhase, string> = {
  pending: 'Waiting for your decision. No edits yet.',
  denied: 'Request denied. Both files are unchanged.',
  approved: 'Approved once. Both changes applied in the simulation.',
};

export const GOAL_GATE_LABELS: Record<GoalSimPhase, string> = {
  blocked: 'Blocked by prerequisite',
  'ready-to-verify': 'Ready to verify',
  complete: 'Goal complete',
};

const QUESTION_PHASES: readonly QuestionSimPhase[] = ['ready', 'streaming', 'answered'];
const CODING_PHASES: readonly CodingSimPhase[] = ['pending', 'denied', 'approved'];
const GOAL_PHASES: readonly GoalSimPhase[] = ['blocked', 'ready-to-verify', 'complete'];
const CODING_ACTIONS: readonly CodingSimAction[] = ['dismiss', 'deny', 'approve'];
const GOAL_ACTIONS: readonly GoalSimAction[] = ['complete-prerequisite', 'verify'];

function includes<T extends string>(values: readonly T[], candidate: unknown): candidate is T {
  return typeof candidate === 'string' && (values as readonly string[]).includes(candidate);
}

/** Initial fixture end states: question ready, coding pending, goal blocked. */
export function initialScenarioSimState(): ScenarioSimState {
  return { question: 'ready', coding: 'pending', goal: 'blocked' };
}

function isValidSimState(value: unknown): value is ScenarioSimState {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    return false;
  }
  const record = value as Record<string, unknown>;
  const keys = Object.keys(record);
  return (
    keys.length === 3 &&
    keys.includes('question') &&
    keys.includes('coding') &&
    keys.includes('goal') &&
    includes(QUESTION_PHASES, record.question) &&
    includes(CODING_PHASES, record.coding) &&
    includes(GOAL_PHASES, record.goal)
  );
}

/**
 * Fixed token exposed on the shell root for one scenario, or `null` for an
 * invalid scenario or state.
 */
export function scenarioSimToken(state: unknown, scenarioId: unknown): string | null {
  if (
    !isValidSimState(state) ||
    !includes<ScenarioSimId>(['question', 'coding', 'goal'], scenarioId)
  ) {
    return null;
  }
  if (scenarioId === 'question') {
    return `question-${state.question}`;
  }
  if (scenarioId === 'coding') {
    return `coding-${state.coding}`;
  }
  return state.goal === 'complete' ? 'goal-complete' : `goal-${state.goal}`;
}

/**
 * Split a recorded answer into exactly three ordered non-empty chunks whose
 * space-joined concatenation equals the input text.
 *
 * Deterministic: the split picks the word boundaries nearest one-third and
 * two-thirds of the text length. Returns `null` for a non-string, empty text,
 * repeated or edge whitespace, or fewer than three words.
 */
export function scenarioAnswerChunks(text: unknown): string[] | null {
  if (typeof text !== 'string' || text.length === 0) {
    return null;
  }
  const parts = text.split(' ');
  if (parts.length < 3 || parts.some((part) => part.length === 0)) {
    return null;
  }
  const prefixLength = (boundaryIndex: number): number =>
    parts.slice(0, boundaryIndex + 1).join(' ').length;
  // First boundary: last word of chunk 1, leaving at least two words behind.
  let first = -1;
  let firstDistance = Number.POSITIVE_INFINITY;
  for (let index = 0; index <= parts.length - 3; index += 1) {
    const distance = Math.abs(prefixLength(index) - text.length / 3);
    if (distance < firstDistance) {
      first = index;
      firstDistance = distance;
    }
  }
  // Second boundary: last word of chunk 2, leaving at least one word behind.
  let secondBoundary = -1;
  let secondDistance = Number.POSITIVE_INFINITY;
  for (let index = first + 1; index <= parts.length - 2; index += 1) {
    const distance = Math.abs(prefixLength(index) - (text.length * 2) / 3);
    if (distance < secondDistance) {
      secondBoundary = index;
      secondDistance = distance;
    }
  }
  if (first < 0 || secondBoundary <= first || secondBoundary >= parts.length - 1) {
    return null;
  }
  const chunks = [
    parts.slice(0, first + 1).join(' '),
    parts.slice(first + 1, secondBoundary + 1).join(' '),
    parts.slice(secondBoundary + 1).join(' '),
  ];
  if (chunks.some((chunk) => chunk.length === 0) || chunks.join(' ') !== text) {
    return null;
  }
  return chunks;
}

/** Per-chunk reveal interval; reduced motion reveals the answer instantly. */
export function chunkIntervalMs(reducedMotion: unknown): number {
  return reducedMotion === true ? 0 : QUESTION_CHUNK_INTERVAL_MS;
}

/**
 * Coding end state transition. Dismissing, closing or reading the request is
 * a no-decision no-op; only `deny` or `approve` may resolve a pending request.
 */
export function nextCodingSimState(current: unknown, action: unknown): CodingSimPhase | null {
  if (!includes(CODING_PHASES, current) || !includes(CODING_ACTIONS, action)) {
    return null;
  }
  if (action === 'dismiss') {
    return current === 'pending' ? 'pending' : null;
  }
  if (current !== 'pending') {
    return null;
  }
  return action === 'deny' ? 'denied' : 'approved';
}

/** True only when the simulated coding edit was approved (token `coding-approved`). */
export function simulatedEditApplied(state: unknown): boolean {
  return isValidSimState(state) && state.coding === 'approved';
}

/**
 * Goal end state transition: completing the prerequisite is accepted only
 * while blocked, and verification only while ready to verify.
 */
export function nextGoalSimState(current: unknown, action: unknown): GoalSimPhase | null {
  if (!includes(GOAL_PHASES, current) || !includes(GOAL_ACTIONS, action)) {
    return null;
  }
  if (action === 'complete-prerequisite') {
    return current === 'blocked' ? 'ready-to-verify' : null;
  }
  return current === 'ready-to-verify' ? 'complete' : null;
}

/** Verification is enabled only for the ready-to-verify goal state. */
export function goalVerificationEnabled(state: unknown): boolean {
  return state === 'ready-to-verify';
}

/** Reset one scenario's simulation state; invalid input returns `null`. */
export function resetScenarioSimState(
  state: unknown,
  scenarioId: unknown,
): ScenarioSimState | null {
  if (
    !isValidSimState(state) ||
    !includes<ScenarioSimId>(['question', 'coding', 'goal'], scenarioId)
  ) {
    return null;
  }
  const initial = initialScenarioSimState();
  if (scenarioId === 'question') {
    return { ...state, question: initial.question };
  }
  if (scenarioId === 'coding') {
    return { ...state, coding: initial.coding };
  }
  return { ...state, goal: initial.goal };
}

export function codingOutcomeLabel(state: unknown): string | null {
  return includes(CODING_PHASES, state) ? CODING_SIM_OUTCOME_LABELS[state] : null;
}

export function goalGateLabel(state: unknown): string | null {
  return includes(GOAL_PHASES, state) ? GOAL_GATE_LABELS[state] : null;
}
