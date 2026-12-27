import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { Shell } from '@impkeeper/design-system';
import { fixture, hiddenReasoningMarker } from '../src/fixtures';
import { clickSetting, closeSettings, openSettings } from './settings';

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
});

const ANSWER =
  'The fixture configuration sets a 60-second cache lifetime in src/config.js. This answer is recorded fixture text, not a live model response.';

function renderShell() {
  const view = render(<Shell fixture={fixture} />);
  // Dismiss the unlock notice so only the answer stream owns timers.
  const markSeen = screen.queryByTestId('achievement-toast-mark-seen');
  if (markSeen) {
    fireEvent.click(markSeen);
  }
  return view;
}

function advance(ms: number): void {
  act(() => {
    vi.advanceTimersByTime(ms);
  });
}

describe('question scenario end state', () => {
  it('streams three recorded chunks at 350 ms each and announces start and completion once', () => {
    vi.useFakeTimers();
    const { container } = renderShell();
    const root = screen.getByTestId('shell-root');
    expect(root.getAttribute('data-scenario-sim')).toBe('question-ready');
    const button = screen.getByTestId('ask-sample-question') as HTMLButtonElement;
    expect(button.textContent).toBe('Ask sample question');
    expect(screen.getByTestId('simulated-answer').textContent).toContain(
      'No simulated answer yet.',
    );

    fireEvent.click(button);
    expect(root.getAttribute('data-scenario-sim')).toBe('question-streaming');
    expect(button.disabled).toBe(true);
    expect(screen.getByTestId('simulation-status').textContent).toBe('Answer started (simulation)');
    expect(screen.getByTestId('simulated-answer').getAttribute('data-stream-state')).toBe(
      'streaming',
    );
    expect(screen.queryByTestId('answer-chunk-0')).toBeNull();

    advance(350);
    expect(screen.getByTestId('answer-chunk-0')).toBeTruthy();
    expect(screen.queryByTestId('answer-chunk-1')).toBeNull();
    expect(screen.getByTestId('simulation-status').textContent).toBe('Answer started (simulation)');

    advance(350);
    expect(screen.getByTestId('answer-chunk-1')).toBeTruthy();
    expect(screen.queryByTestId('answer-chunk-2')).toBeNull();
    expect(screen.getByTestId('simulation-status').textContent).toBe('Answer started (simulation)');

    advance(350);
    expect(screen.getByTestId('answer-chunk-2')).toBeTruthy();
    expect(root.getAttribute('data-scenario-sim')).toBe('question-answered');
    expect(screen.getByTestId('simulation-status').textContent).toBe(
      'Answer complete (simulation)',
    );
    expect(screen.getByTestId('simulated-answer').getAttribute('data-stream-state')).toBe(
      'answered',
    );
    const streamed = ['answer-chunk-0', 'answer-chunk-1', 'answer-chunk-2'].map(
      (id) => screen.getByTestId(id).textContent ?? '',
    );
    expect(streamed.join(' ')).toBe(ANSWER);
    expect(button.textContent).toBe('Replay answer');
    expect(button.disabled).toBe(false);

    // Grouped activity and the active project stay in place.
    expect(screen.getByRole('region', { name: 'Grouped activity' })).toBeTruthy();
    expect(screen.getByTestId('thread').textContent).toContain('60-second cache lifetime');
    expect(screen.getByTestId('project-nav').textContent).toContain('Tidepool');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);

    // Replay restarts the stream from zero chunks.
    fireEvent.click(button);
    expect(root.getAttribute('data-scenario-sim')).toBe('question-streaming');
    expect(screen.queryByTestId('answer-chunk-0')).toBeNull();
    expect(screen.getByTestId('simulation-status').textContent).toBe('Answer started (simulation)');
    advance(350);
    advance(350);
    advance(350);
    expect(screen.getByTestId('simulation-status').textContent).toBe(
      'Answer complete (simulation)',
    );
  });

  it('reveals the whole answer instantly without timers under reduced motion', () => {
    vi.useFakeTimers();
    renderShell();
    openSettings('motion');
    const reduce = screen.getByTestId('reduce-motion-sim') as HTMLInputElement;
    fireEvent.click(reduce);
    expect(reduce.checked).toBe(true);
    closeSettings();
    const button = screen.getByTestId('ask-sample-question');
    fireEvent.click(button);
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'question-answered',
    );
    expect(screen.getByTestId('answer-chunk-2')).toBeTruthy();
    expect(screen.getByTestId('simulation-status').textContent).toBe(
      'Answer complete (simulation)',
    );
    // jsdom queues zero-delay focus events for the Settings window.
    advance(0);
    expect(vi.getTimerCount()).toBe(0);
    expect(screen.getByTestId('simulated-answer').getAttribute('data-stream-state')).toBe(
      'answered',
    );
  });

  it('reveals the remaining chunks instantly when reduced motion is enabled mid-stream', () => {
    vi.useFakeTimers();
    renderShell();
    fireEvent.click(screen.getByTestId('ask-sample-question'));
    advance(350);
    expect(screen.getByTestId('answer-chunk-0')).toBeTruthy();
    expect(screen.queryByTestId('answer-chunk-1')).toBeNull();
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'question-streaming',
    );
    clickSetting('reduce-motion-sim');
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'question-answered',
    );
    expect(screen.getByTestId('answer-chunk-2')).toBeTruthy();
    expect(screen.getByTestId('simulation-status').textContent).toBe(
      'Answer complete (simulation)',
    );
    advance(0);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('cancels the stream timer on reset and scenario change', () => {
    vi.useFakeTimers();
    renderShell();
    fireEvent.click(screen.getByTestId('ask-sample-question'));
    fireEvent.click(screen.getByRole('button', { name: /Reset scenario/ }));
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'question-ready',
    );
    expect(screen.queryByTestId('answer-chunk-0')).toBeNull();
    expect(screen.getByTestId('simulation-status').textContent).toBe('');
    advance(2000);
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'question-ready',
    );
    expect(screen.queryByTestId('answer-chunk-0')).toBeNull();

    fireEvent.click(screen.getByTestId('ask-sample-question'));
    fireEvent.click(screen.getByTestId('scenario-coding'));
    advance(2000);
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'coding-pending',
    );
    expect(screen.queryByTestId('simulated-answer')).toBeNull();
  });

  it('cancels the stream timer on unmount without delayed state updates', () => {
    vi.useFakeTimers();
    const { unmount } = renderShell();
    fireEvent.click(screen.getByTestId('ask-sample-question'));
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'question-streaming',
    );
    expect(vi.getTimerCount()).toBe(1);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
    expect(() => advance(2000)).not.toThrow();
  });
});

describe('coding scenario end state', () => {
  it('shows both recorded diffs and keeps the request pending on open, dismiss and Esc', () => {
    renderShell();
    fireEvent.click(screen.getByTestId('scenario-coding'));
    const root = screen.getByTestId('shell-root');
    expect(root.getAttribute('data-scenario-sim')).toBe('coding-pending');
    const pendingBefore = screen.getByTestId('pending-approval').textContent;
    expect(pendingBefore).toContain('Waiting for your decision. No edits yet.');

    const openButton = screen.getByTestId('review-request-open');
    fireEvent.click(openButton);
    const dialog = screen.getByTestId('approval-review-dialog');
    expect(dialog.getAttribute('role')).toBe('dialog');
    expect(dialog.getAttribute('aria-modal')).toBe('true');
    expect(document.activeElement).toBe(dialog);
    expect(within(dialog).getByText(/Fixture request: apply the proposed patch/)).toBeTruthy();
    expect(screen.getByTestId('review-diff').getAttribute('data-file')).toBe('src/config.js');
    expect(screen.getByTestId('review-removed').textContent).toBe('- export const TTL = 60;');
    expect(screen.getByTestId('review-added').textContent).toBe('+ export const TTL = 30;');
    expect(screen.getByTestId('review-file-0').getAttribute('aria-pressed')).toBe('true');

    // Clicking switches the recorded diff; keyboard switching is covered in Playwright.
    fireEvent.click(screen.getByTestId('review-file-1'));
    expect(screen.getByTestId('review-diff').getAttribute('data-file')).toBe('test/cache.js');
    expect(screen.getByTestId('review-removed').textContent).toBe('- expect(TTL).toBe(60);');
    expect(screen.getByTestId('review-added').textContent).toBe('+ expect(TTL).toBe(30);');
    expect(screen.getByTestId('review-file-1').getAttribute('aria-pressed')).toBe('true');
    fireEvent.click(screen.getByTestId('review-file-0'));
    expect(screen.getByTestId('review-diff').getAttribute('data-file')).toBe('src/config.js');

    // Reading never approves: the request stays pending and no edit is applied.
    expect(root.getAttribute('data-scenario-sim')).toBe('coding-pending');
    expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);

    fireEvent.click(screen.getByTestId('review-dismiss'));
    expect(screen.queryByTestId('approval-review-dialog')).toBeNull();
    expect(root.getAttribute('data-scenario-sim')).toBe('coding-pending');
    expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);
    expect(document.activeElement).toBe(screen.getByTestId('review-request-open'));

    // Esc closes the dialog without deciding.
    fireEvent.click(screen.getByTestId('review-request-open'));
    fireEvent.keyDown(screen.getByTestId('approval-review-dialog'), { key: 'Escape' });
    expect(screen.queryByTestId('approval-review-dialog')).toBeNull();
    expect(root.getAttribute('data-scenario-sim')).toBe('coding-pending');
    expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);

    // Global shortcuts stay inert while the modal review dialog is open.
    fireEvent.click(screen.getByTestId('review-request-open'));
    const openDialog = screen.getByTestId('approval-review-dialog');
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    expect(screen.queryByRole('dialog', { name: 'Command palette' })).toBeNull();
    expect(screen.getByTestId('approval-review-dialog')).toBe(openDialog);
    expect(document.activeElement).toBe(openDialog);
    fireEvent.keyDown(openDialog, { key: 'Escape' });
    expect(screen.queryByTestId('approval-review-dialog')).toBeNull();
    expect(root.getAttribute('data-scenario-sim')).toBe('coding-pending');
  });

  it('records denial with both files unchanged and restores pending only on reset', () => {
    const { container } = renderShell();
    fireEvent.click(screen.getByTestId('scenario-coding'));
    const filesBefore = screen.getByTestId('changed-files').textContent;
    fireEvent.click(screen.getByTestId('review-request-open'));
    fireEvent.click(screen.getByTestId('review-deny'));
    expect(screen.queryByTestId('approval-review-dialog')).toBeNull();
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'coding-denied',
    );
    expect(screen.getByTestId('coding-simulation-state').textContent).toBe(
      'Request denied. Both files are unchanged.',
    );
    expect(screen.getByTestId('simulation-status').textContent).toBe(
      'Request denied (simulation): no files changed',
    );
    expect(screen.getByTestId('changed-files').textContent).toBe(filesBefore);
    expect(screen.queryByTestId('review-request-open')).toBeNull();
    expect(document.activeElement).toBe(screen.getByTestId('pending-approval'));
    expect(container.textContent).not.toContain(hiddenReasoningMarker);

    // Separate runs: reset returns to the initial pending request.
    fireEvent.click(screen.getByRole('button', { name: /Reset scenario/ }));
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'question-ready',
    );
    fireEvent.click(screen.getByTestId('scenario-coding'));
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'coding-pending',
    );
    expect(screen.getByTestId('coding-simulation-state').textContent).toBe(
      'Waiting for your decision. No edits yet.',
    );
    expect(screen.getByTestId('review-request-open')).toBeTruthy();
  });

  it('advances the simulated edit only on approval', () => {
    renderShell();
    fireEvent.click(screen.getByTestId('scenario-coding'));
    fireEvent.click(screen.getByTestId('review-request-open'));
    fireEvent.click(screen.getByTestId('review-approve'));
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'coding-approved',
    );
    expect(screen.getByTestId('coding-simulation-state').textContent).toBe(
      'Approved once. Both changes applied in the simulation.',
    );
    expect(screen.getByTestId('simulation-status').textContent).toBe(
      'Simulated edit applied: no files written',
    );
    expect(document.activeElement).toBe(screen.getByTestId('pending-approval'));
    expect(screen.queryByTestId('review-request-open')).toBeNull();
    expect(screen.getByTestId('changed-files').textContent).toContain('src/config.js');
  });

  it('keeps simulation state across view, layout, palette and appearance changes and out of localStorage', () => {
    renderShell();
    fireEvent.click(screen.getByTestId('scenario-coding'));
    fireEvent.click(screen.getByTestId('review-request-open'));
    fireEvent.click(screen.getByTestId('review-approve'));
    const root = screen.getByTestId('shell-root');

    fireEvent.click(screen.getByTestId('view-board'));
    expect(root.getAttribute('data-scenario-sim')).toBe('coding-approved');
    fireEvent.click(screen.getByTestId('view-conversation'));
    expect(root.getAttribute('data-scenario-sim')).toBe('coding-approved');
    fireEvent.click(screen.getByTestId('layout-preset-focus'));
    clickSetting('family-ion');
    clickSetting('appearance-light');
    clickSetting('motion-calm');
    expect(root.getAttribute('data-scenario-sim')).toBe('coding-approved');
    expect(screen.getByTestId('coding-simulation-state').textContent).toBe(
      'Approved once. Both changes applied in the simulation.',
    );
    const stored = localStorage.getItem('impkeeper.shell.layout.v1') ?? '';
    expect(stored).not.toContain('coding-approved');
    expect(stored).not.toContain('approved');
    expect(stored).not.toContain('question-');
    expect(stored).not.toContain('goal-');
    expect(stored).not.toContain('scenario');
    expect(stored).not.toContain('stream');

    // Switching scenario resets the newly selected scenario only.
    fireEvent.click(screen.getByTestId('scenario-question'));
    expect(root.getAttribute('data-scenario-sim')).toBe('question-ready');
    fireEvent.click(screen.getByTestId('scenario-coding'));
    expect(root.getAttribute('data-scenario-sim')).toBe('coding-pending');
  });
});

describe('goal scenario end state', () => {
  it('keeps the dependent blocked until its prerequisite is satisfied and marks the gate', () => {
    renderShell();
    fireEvent.click(screen.getByTestId('scenario-goal'));
    const root = screen.getByTestId('shell-root');
    expect(root.getAttribute('data-scenario-sim')).toBe('goal-blocked');
    const gate = screen.getByTestId('goal-gate');
    expect(gate.getAttribute('data-gate-state')).toBe('blocked');
    expect(gate.textContent).toBe('Blocked by prerequisite');
    const dependency = screen.getByTestId('goal-gate-task-goal-build-task-goal-verify');
    expect(dependency.getAttribute('data-satisfied')).toBe('false');
    expect(dependency.textContent).toContain('Blocked by prerequisite');

    const complete = screen.getByTestId('complete-prerequisite') as HTMLButtonElement;
    const verify = screen.getByTestId('run-verification') as HTMLButtonElement;
    expect(complete.disabled).toBe(false);
    expect(verify.disabled).toBe(true);

    fireEvent.click(complete);
    expect(root.getAttribute('data-scenario-sim')).toBe('goal-ready-to-verify');
    expect(screen.getByTestId('simulation-status').textContent).toBe(
      'Prerequisite satisfied (simulation)',
    );
    expect(screen.getByTestId('goal-gate').getAttribute('data-gate-state')).toBe('ready-to-verify');
    expect(screen.getByTestId('goal-gate').textContent).toBe('Ready to verify');
    expect(
      screen
        .getByTestId('goal-gate-task-goal-build-task-goal-verify')
        .getAttribute('data-satisfied'),
    ).toBe('true');
    expect(screen.getByTestId('goal-gate-task-goal-build-task-goal-verify').textContent).toContain(
      'Satisfied (simulation)',
    );
    expect(complete.disabled).toBe(true);
    expect(verify.disabled).toBe(false);

    fireEvent.click(verify);
    expect(root.getAttribute('data-scenario-sim')).toBe('goal-complete');
    expect(screen.getByTestId('goal-gate').getAttribute('data-gate-state')).toBe('complete');
    expect(screen.getByTestId('goal-gate').textContent).toBe('Goal complete');
    expect(complete.disabled).toBe(true);
    expect(verify.disabled).toBe(true);
    expect(screen.getByTestId('simulation-status').textContent).toBe('Goal complete (simulation)');
  });

  it('refuses invalid transitions and keeps the recorded graph dependencies unchanged', () => {
    renderShell();
    fireEvent.click(screen.getByTestId('scenario-goal'));
    const complete = screen.getByTestId('complete-prerequisite') as HTMLButtonElement;
    const verify = screen.getByTestId('run-verification') as HTMLButtonElement;
    expect(verify.disabled).toBe(true);
    fireEvent.click(verify);
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe('goal-blocked');
    fireEvent.click(complete);
    fireEvent.click(complete);
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'goal-ready-to-verify',
    );
    fireEvent.click(verify);
    fireEvent.click(verify);
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'goal-complete',
    );

    // The recorded graph still shows its recorded dependency state.
    fireEvent.click(screen.getByTestId('view-graph'));
    expect(screen.getByTestId('graph-layer-0').textContent).toBeTruthy();
    expect(screen.getByTestId('shell-root').getAttribute('data-scenario-sim')).toBe(
      'goal-complete',
    );
  });
});
