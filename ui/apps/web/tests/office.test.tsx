import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { Shell, validateShellFixture } from '@impkeeper/design-system';
import { fixture, hiddenReasoningMarker } from '../src/fixtures';

afterEach(() => {
  cleanup();
  localStorage.clear();
});

const AUTHORITY_BUTTONS =
  /^(approve|deny|pause|stop|cancel|resume|steer|retry|reorder|reassign|inspect|follow|replay)\b/i;
const OFFICE_VIEW_ONLY_CONTROLS: Record<string, { testId: string; labels: readonly string[] }> = {
  motion: { testId: 'office-motion-toggle', labels: ['Pause motion', 'Resume motion'] },
  'jump-live': { testId: 'office-jump-live', labels: ['Jump to live'] },
};

const AUTHORITY_BUTTON_SELECTOR =
  'button, [role="button"], input[type="button"], input[type="submit"], input[type="reset"]';

/**
 * Accessible-name approximation in accname order: aria-labelledby, aria-label,
 * content (or input value), then title.
 */
function accessibleName(element: Element): string {
  const normalise = (value: string | null): string => (value ?? '').replace(/\s+/g, ' ').trim();
  const labelledBy = element.getAttribute('aria-labelledby');
  if (labelledBy !== null && normalise(labelledBy).length > 0) {
    const text = normalise(
      labelledBy
        .split(/\s+/)
        .map((id) => document.getElementById(id)?.textContent ?? '')
        .join(' '),
    );
    if (text.length > 0) {
      return text;
    }
  }
  const ariaLabel = normalise(element.getAttribute('aria-label'));
  if (ariaLabel.length > 0) {
    return ariaLabel;
  }
  const content = normalise(
    element.tagName === 'INPUT' ? element.getAttribute('value') : element.textContent,
  );
  if (content.length > 0) {
    return content;
  }
  return normalise(element.getAttribute('title'));
}

/**
 * Task-authority buttons: the closed authority-verb regex over the button's
 * accessible name, excluding only the fixed view-only office controls
 * (known `data-office-control` value, exact `data-testid` and exact label).
 */
function authorityButtons(container: HTMLElement): Element[] {
  return Array.from(container.querySelectorAll(AUTHORITY_BUTTON_SELECTOR)).filter((button) => {
    const label = accessibleName(button);
    if (!AUTHORITY_BUTTONS.test(label)) {
      return false;
    }
    const control = button.getAttribute('data-office-control');
    if (
      control !== null &&
      Object.prototype.hasOwnProperty.call(OFFICE_VIEW_ONLY_CONTROLS, control)
    ) {
      const allowed = OFFICE_VIEW_ONLY_CONTROLS[control]!;
      if (button.getAttribute('data-testid') === allowed.testId && allowed.labels.includes(label)) {
        return false;
      }
    }
    return true;
  });
}

describe('activity office view in jsdom', () => {
  it('renders the eta floor with four permanent desks, waiting count and ambient motion read-only', () => {
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-eta'));
    fireEvent.click(screen.getByTestId('view-office'));
    expect(screen.getByTestId('view-office').getAttribute('aria-pressed')).toBe('true');
    const office = screen.getByTestId('task-view-office');
    expect(office.textContent).toContain('Activity office');
    expect(screen.getByTestId('office-floor').textContent).toContain('project-tidepool');
    expect(screen.getByTestId('office-floor').textContent).toContain('Tidepool');
    expect(screen.getByTestId('office-waiting-count').textContent).toBe('Waiting off-screen: 1');
    for (let index = 0; index < 4; index += 1) {
      expect(screen.getByTestId(`office-desk-${index}`).textContent).not.toContain('Empty desk');
    }
    expect(screen.getByTestId('office-worker-lead:task-eta-deadline').textContent).toContain(
      'Lead',
    );
    expect(screen.getByTestId('office-worker-lead:task-eta-deadline').textContent).toContain(
      'Working',
    );
    expect(screen.getByTestId('office-worker-lead:task-eta-deadline').textContent).toContain(
      'Laptop',
    );
    expect(screen.getByTestId('office-bubble-lead:task-eta-deadline').textContent).toContain(
      'saving',
    );
    expect(screen.getByTestId('office-worker-lead:task-eta-unknown').textContent).toContain('Tea');
    expect(screen.getByTestId('office-worker-lead:task-eta-quota').textContent).toContain('Water');
    expect(screen.getByTestId('office-worker-lead:task-eta-quota').textContent).toContain(
      'Waiting',
    );
    expect(screen.getByTestId('office-worker-lead:task-eta-resumed').textContent).toContain(
      'Energy',
    );
    expect(screen.queryByTestId('office-worker-lead:task-eta-paused')).toBeNull();
    expect(screen.getByTestId('office-desks').textContent).not.toContain('task-eta-paused');
    expect(screen.getByTestId('office-shared-seat-0').textContent).toContain('Empty desk');
    expect(screen.getByTestId('office-shared-seat-1').textContent).toContain('Empty desk');
    const ambient = screen.getByTestId('office-ambient');
    expect(ambient.getAttribute('data-plant-motion')).toBe('true');
    expect(ambient.getAttribute('data-window-motion')).toBe('true');
    expect(ambient.textContent).toContain('Plant motion');
    expect(ambient.textContent).toContain('Window motion');
    expect(screen.getByTestId('office-whiteboard').textContent).toContain('No completed tasks.');
    expect(screen.getByTestId('office-deliveries').textContent).toContain(
      'No verified deliveries.',
    );

    fireEvent.click(screen.getByTestId('office-worker-lead:task-eta-quota'));
    expect(
      screen.getByTestId('office-worker-lead:task-eta-quota').getAttribute('aria-current'),
    ).toBe('true');
    expect(screen.getByTestId('task-detail').textContent).toContain('Sync tide stations');
    expect(screen.getByTestId('office-worker-detail-eta').textContent).toMatch(/^No ETA/);
    fireEvent.click(screen.getByTestId('office-worker-lead:task-eta-deadline'));
    expect(screen.getByTestId('office-worker-detail-eta').textContent).toMatch(
      /^ca\. .+ · Deadline$/,
    );

    expect(authorityButtons(container)).toHaveLength(0);
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
    expect(office.textContent).not.toContain('Achievement');
    expect(office.querySelector('[data-testid*="achievement"]')).toBeNull();
  });

  it('renders the shared-desk subagent, delivery and completed-task whiteboard', () => {
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-office'));
    expect(screen.getByTestId('office-waiting-count').textContent).toBe('Waiting off-screen: 0');
    expect(screen.getByTestId('office-desk-0').textContent).toContain('lead:task-goal-verify');
    expect(screen.getByTestId('office-desk-0').textContent).toContain('Blocked');
    expect(screen.getByTestId('office-desk-0').textContent).toContain('Tea');
    for (let index = 1; index < 4; index += 1) {
      expect(screen.getByTestId(`office-desk-${index}`).textContent).toContain('Empty desk');
    }
    const subagent = screen.getByTestId('office-worker-subagent:task-goal-verify:slot-audit');
    expect(subagent.textContent).toContain('Subagent');
    expect(subagent.textContent).toContain('Blocked');
    expect(subagent.textContent).toContain('Laptop');
    expect(screen.getByTestId('office-shared-seat-0').textContent).toContain(
      'subagent:task-goal-verify:slot-audit',
    );
    expect(screen.getByTestId('office-shared-seat-1').textContent).toContain('Empty desk');
    const whiteboard = screen.getByTestId('office-whiteboard');
    expect(whiteboard.textContent).toContain('completed tasks (1)');
    expect(whiteboard.textContent).toContain('task-goal-build');
    const deliveries = screen.getByTestId('office-deliveries');
    expect(deliveries.textContent).toContain('Verified deliveries (1)');
    expect(deliveries.textContent).toContain('task-goal-build');
    expect(deliveries.textContent).toContain('slot-check');
    expect(deliveries.textContent).toContain('1 receipts');

    fireEvent.click(subagent);
    expect(subagent.getAttribute('aria-current')).toBe('true');
    expect(screen.getByTestId('task-detail').textContent).toContain('Independent verification');
    expect(authorityButtons(container)).toHaveLength(0);
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('keeps every desk and the ambient flags in an empty office and lists the whiteboard', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-question'));
    fireEvent.click(screen.getByTestId('view-office'));
    for (let index = 0; index < 4; index += 1) {
      expect(screen.getByTestId(`office-desk-${index}`).textContent).toContain('Empty desk');
    }
    expect(screen.getByTestId('office-waiting-count').textContent).toBe('Waiting off-screen: 0');
    expect(screen.queryByTestId('office-worker-lead:task-cache-question')).toBeNull();
    expect(screen.getByTestId('office-whiteboard').textContent).toContain('task-cache-question');
    const ambient = screen.getByTestId('office-ambient');
    expect(ambient.getAttribute('data-plant-motion')).toBe('true');
    expect(ambient.getAttribute('data-window-motion')).toBe('true');
  });

  it('fails closed on malformed recorded office facts without partial office state', () => {
    const broken = structuredClone(fixture);
    const verifyEvents = broken.scenarios[2]!.tasks[1]!.events;
    const last = verifyEvents[verifyEvents.length - 1]!;
    delete last.payload.to;
    const parsed = validateShellFixture(broken);
    expect(parsed.ok).toBe(true);
    const { container } = render(<Shell fixture={parsed.ok ? parsed.value : fixture} />);
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-office'));
    const alert = screen.getByTestId('office-projection-error');
    expect(alert.getAttribute('role')).toBe('alert');
    expect(alert.textContent).toContain('interface_office_payload');
    expect(screen.queryByTestId('office-controls')).toBeNull();
    expect(screen.getByTestId('office-worker-detail').textContent).toContain(
      'Office projection unavailable.',
    );
    expect(screen.queryByTestId('office-desks')).toBeNull();
    expect(screen.queryByTestId('office-shared-desk')).toBeNull();
    expect(screen.queryByTestId('office-whiteboard')).toBeNull();
    expect(screen.queryByTestId('office-worker-lead:task-goal-build')).toBeNull();
    expect(container.textContent).not.toContain(hiddenReasoningMarker);

    const mismatch = structuredClone(fixture);
    mismatch.scenarios[2]!.tasks[0]!.status = 'running';
    const parsedMismatch = validateShellFixture(mismatch);
    expect(parsedMismatch.ok).toBe(true);
    cleanup();
    render(<Shell fixture={parsedMismatch.ok ? parsedMismatch.value : fixture} />);
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-office'));
    expect(screen.getByTestId('office-projection-error').textContent).toContain(
      'interface_office_payload',
    );
  });

  it('merges recorded events in sequence order when scenario tasks are listed out of sequence', () => {
    const reordered = structuredClone(fixture);
    reordered.scenarios[2]!.tasks.reverse();
    const parsed = validateShellFixture(reordered);
    expect(parsed.ok).toBe(true);
    render(<Shell fixture={parsed.ok ? parsed.value : fixture} />);
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-office'));
    // Reversed task order concatenates seq 13-14 before seq 9-12; the producer
    // merge sorts by recorded seq so the office still renders the full floor.
    expect(screen.getByTestId('office-desk-0').textContent).toContain('lead:task-goal-verify');
    expect(screen.getByTestId('office-whiteboard').textContent).toContain('task-goal-build');
    expect(screen.getByTestId('office-worker-subagent:task-goal-verify:slot-audit')).toBeTruthy();
    expect(screen.queryByTestId('office-projection-error')).toBeNull();
  });

  it('replaces the office view with the visible resync card when the recorded stream fails', () => {
    const broken = structuredClone(fixture);
    const events = broken.scenarios[0]!.tasks[0]!.events;
    events[1]!.seq = events[0]!.seq;
    render(<Shell fixture={broken} />);
    fireEvent.click(screen.getByTestId('view-office'));
    expect(screen.getByTestId('fixture-stream-resync-card')).toBeTruthy();
    expect(screen.queryByTestId('task-view-office')).toBeNull();
  });

  it('preserves the office view across layout presets and scenarios and resets to conversation', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-coding'));
    fireEvent.click(screen.getByTestId('view-office'));
    const pendingBefore = screen.getByTestId('pending-approval').textContent;
    expect(screen.getByTestId('office-desk-0').textContent).toContain('lead:task-coding-ttl');
    for (const preset of ['focus', 'control-center', 'workbench']) {
      fireEvent.click(screen.getByTestId(`layout-preset-${preset}`));
      expect(screen.getByTestId('view-office').getAttribute('aria-pressed')).toBe('true');
      expect(screen.getByTestId('task-view-office')).toBeTruthy();
      expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);
    }
    fireEvent.click(screen.getByTestId('scenario-goal'));
    expect(screen.getByTestId('view-office').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('office-worker-subagent:task-goal-verify:slot-audit')).toBeTruthy();
    fireEvent.click(screen.getByText('Reset scenario'));
    expect(screen.getByTestId('view-conversation').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('thread')).toBeTruthy();
  });

  it('pauses and resumes office motion and starts paused under reduced motion', () => {
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-eta'));
    fireEvent.click(screen.getByTestId('view-office'));
    const office = screen.getByTestId('task-view-office');
    expect(office.getAttribute('data-office-motion')).toBe('running');
    const detailBefore = screen.getByTestId('task-detail').textContent;
    const toggle = screen.getByTestId('office-motion-toggle') as HTMLButtonElement;
    expect(toggle.getAttribute('data-office-control')).toBe('motion');
    expect(toggle.textContent).toContain('Pause motion');
    expect(toggle.disabled).toBe(false);
    expect(screen.getByTestId('office-motion-state').textContent).toContain(
      'Office motion: running',
    );
    fireEvent.click(toggle);
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'paused',
    );
    expect(screen.getByTestId('office-motion-toggle').textContent).toContain('Resume motion');
    expect(screen.getByTestId('office-motion-state').textContent).toBe('Office motion: paused');
    fireEvent.click(screen.getByTestId('office-motion-toggle'));
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'running',
    );
    expect(screen.getByTestId('task-detail').textContent).toBe(detailBefore);

    fireEvent.click(screen.getByTestId('reduce-motion-sim'));
    expect(screen.getByTestId('shell-root').getAttribute('data-reduce-motion')).toBe('true');
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'paused',
    );
    const reducedToggle = screen.getByTestId('office-motion-toggle') as HTMLButtonElement;
    expect(reducedToggle.textContent).toContain('Resume motion');
    expect(reducedToggle.disabled).toBe(true);
    expect(screen.getByTestId('office-motion-state').textContent).toContain(
      'reduced motion active',
    );
    fireEvent.click(reducedToggle);
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'paused',
    );
    fireEvent.click(screen.getByTestId('reduce-motion-sim'));
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'running',
    );
    // No 2x speed or fast-forward playback control exists.
    expect(screen.queryByRole('button', { name: /2x|speed|fast|forward/i })).toBeNull();
    expect(screen.queryByLabelText(/speed/i)).toBeNull();
    expect(authorityButtons(container)).toHaveLength(0);
    // View-only controls change no pending approval.
    fireEvent.click(screen.getByTestId('scenario-coding'));
    const approvalBefore = screen.getByTestId('pending-approval').textContent;
    fireEvent.click(screen.getByTestId('office-motion-toggle'));
    fireEvent.change(screen.getByTestId('office-replay-point'), { target: { value: '5' } });
    expect(screen.getByTestId('pending-approval').textContent).toBe(approvalBefore);
    // A mislabelled view-only control is never exempted from the authority check.
    const motionButton = screen.getByTestId('office-motion-toggle');
    motionButton.textContent = 'Stop motion';
    expect(authorityButtons(container)).toHaveLength(1);
    // Title-only buttons, aria-labelledby precedence and input buttons are counted.
    const titleOnly = document.createElement('button');
    titleOnly.setAttribute('title', 'Stop task');
    container.appendChild(titleOnly);
    expect(authorityButtons(container)).toHaveLength(2);
    const labelSource = document.createElement('span');
    labelSource.id = 'office-authority-label';
    labelSource.textContent = 'Stop task';
    container.appendChild(labelSource);
    const spoofed = document.createElement('button');
    spoofed.setAttribute('aria-label', 'Pause motion');
    spoofed.setAttribute('aria-labelledby', 'office-authority-label');
    spoofed.setAttribute('data-office-control', 'motion');
    spoofed.setAttribute('data-testid', 'office-motion-toggle');
    spoofed.textContent = 'Pause motion';
    container.appendChild(spoofed);
    expect(authorityButtons(container)).toHaveLength(3);
    const inputButton = document.createElement('input');
    inputButton.type = 'button';
    inputButton.value = 'Stop task';
    container.appendChild(inputButton);
    expect(authorityButtons(container)).toHaveLength(4);
  });

  it('replays an earlier recorded point deterministically and jumps back to live read-only', () => {
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-question'));
    fireEvent.click(screen.getByTestId('view-office'));
    expect(screen.getByRole('group', { name: 'Office view controls' })).toBeTruthy();
    const select = screen.getByTestId('office-replay-point') as HTMLSelectElement;
    expect(select.getAttribute('data-office-control')).toBe('replay');
    expect(Array.from(select.options).map((option) => option.value)).toEqual([
      'live',
      '1',
      '2',
      '3',
    ]);
    expect(Array.from(select.options).map((option) => option.textContent)).toEqual([
      'Live · latest recorded',
      'seq 1 · Task created · task-cache-question',
      'seq 2 · Status changed · task-cache-question',
      'seq 3 · Checkpoint saved · task-cache-question',
    ]);
    expect(select.value).toBe('live');
    expect((screen.getByTestId('office-jump-live') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId('office-whiteboard').textContent).toContain('task-cache-question');
    expect(screen.getByTestId('office-replay-status').textContent).toBe(
      'Live · latest recorded point',
    );
    const detailBefore = screen.getByTestId('task-detail').textContent;

    fireEvent.change(select, { target: { value: '3' } });
    expect(screen.getByTestId('office-replay-status').textContent).toContain(
      'Replaying recorded point seq 3',
    );
    expect(screen.getByTestId('office-whiteboard').textContent).toContain('No completed tasks.');
    expect(screen.getByTestId('office-worker-lead:task-cache-question').textContent).toContain(
      'Working',
    );
    expect(screen.getByTestId('office-bubble-lead:task-cache-question').textContent).toContain(
      'saving',
    );
    expect((screen.getByTestId('office-jump-live') as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByTestId('task-detail').textContent).toBe(detailBefore);
    const replayed = screen.getByTestId('office-desks').textContent;

    // An earlier point shows the created-but-not-yet-running worker.
    fireEvent.change(screen.getByTestId('office-replay-point'), { target: { value: '1' } });
    expect(screen.getByTestId('office-bubble-lead:task-cache-question').textContent).toContain(
      'starting',
    );
    expect(screen.getByTestId('office-worker-lead:task-cache-question').textContent).toContain(
      'Waiting',
    );
    fireEvent.change(screen.getByTestId('office-replay-point'), { target: { value: '3' } });
    expect(screen.getByTestId('office-desks').textContent).toBe(replayed);

    // Office control state survives layout presets and view switches.
    fireEvent.click(screen.getByTestId('layout-preset-focus'));
    fireEvent.click(screen.getByTestId('view-list'));
    expect(screen.queryByTestId('office-worker-detail')).toBeNull();
    fireEvent.click(screen.getByTestId('view-office'));
    expect((screen.getByTestId('office-replay-point') as HTMLSelectElement).value).toBe('3');
    expect(screen.getByTestId('office-desks').textContent).toBe(replayed);

    fireEvent.click(screen.getByTestId('office-jump-live'));
    expect(screen.getByTestId('office-whiteboard').textContent).toContain('task-cache-question');
    expect(screen.getByTestId('office-replay-status').textContent).toBe(
      'Live · latest recorded point',
    );
    expect(screen.queryByTestId('office-worker-lead:task-cache-question')).toBeNull();
    fireEvent.change(screen.getByTestId('office-replay-point'), { target: { value: '3' } });
    expect(screen.getByTestId('office-desks').textContent).toBe(replayed);
    expect(authorityButtons(container)).toHaveLength(0);
  });

  it('shows worker role, status, activity and tool in the shared inspector and clears on task selection', () => {
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-office'));
    expect(screen.getByTestId('office-worker-detail').textContent).toContain(
      'Select a seated worker in the Office view',
    );
    fireEvent.click(screen.getByTestId('office-worker-subagent:task-goal-verify:slot-audit'));
    const detail = screen.getByTestId('office-worker-detail');
    expect(detail.textContent).toContain('subagent:task-goal-verify:slot-audit');
    expect(detail.textContent).toContain('Subagent');
    expect(detail.textContent).toContain('Blocked');
    expect(detail.textContent).toContain('Shared seat 1');
    expect(screen.getByTestId('office-worker-detail-activity').textContent).toBe('blocked');
    expect(screen.getByTestId('office-worker-detail-tool').textContent).toBe('Not recorded');
    expect(detail.querySelector('.sb-office-state .ph')?.getAttribute('aria-hidden')).toBe('true');
    expect(authorityButtons(container)).toHaveLength(0);

    fireEvent.click(screen.getByTestId('task-task-goal-build'));
    expect(screen.getByTestId('office-worker-detail').textContent).toContain(
      'Select a seated worker in the Office view',
    );

    // A recorded replay probe is cleared by worker selection on another task.
    fireEvent.click(screen.getByTestId('replay-probe-saved'));
    expect(screen.getByTestId('replay-success')).toBeTruthy();
    fireEvent.click(screen.getByTestId('office-worker-lead:task-goal-verify'));
    expect(screen.queryByTestId('replay-success')).toBeNull();
    expect(screen.getByTestId('replay-result').textContent).toContain(
      'Choose a recorded cursor probe.',
    );
    expect(screen.getByTestId('office-worker-detail').textContent).toContain('Lead');
    expect(screen.getByTestId('office-worker-detail').textContent).toContain('Desk 1');
    fireEvent.change(screen.getByTestId('office-replay-point'), { target: { value: '9' } });
    expect(screen.getByTestId('office-worker-detail').textContent).toContain(
      'Selected worker is not present at this recorded point.',
    );

    fireEvent.click(screen.getByTestId('scenario-eta'));
    expect(screen.getByTestId('office-replay-status').textContent).toBe(
      'Live · latest recorded point',
    );
    expect(screen.getByTestId('office-worker-detail').textContent).toContain(
      'Select a seated worker in the Office view',
    );
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('persists office control state and resets replay and motion on scenario reset', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-question'));
    fireEvent.click(screen.getByTestId('view-office'));
    const layoutBefore = localStorage.getItem('impkeeper.shell.layout.v1');
    fireEvent.click(screen.getByTestId('office-motion-toggle'));
    fireEvent.change(screen.getByTestId('office-replay-point'), { target: { value: '3' } });
    // Office control state is presentation state, never stored in the layout key.
    expect(localStorage.getItem('impkeeper.shell.layout.v1')).toBe(layoutBefore);
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'paused',
    );
    expect((screen.getByTestId('office-replay-point') as HTMLSelectElement).value).toBe('3');

    fireEvent.click(screen.getByTestId('family-ion'));
    fireEvent.click(screen.getByTestId('appearance-light'));
    fireEvent.click(screen.getByTestId('layout-preset-focus'));
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'paused',
    );
    expect((screen.getByTestId('office-replay-point') as HTMLSelectElement).value).toBe('3');

    // A scenario change resets the recorded point to live and keeps motion paused.
    fireEvent.click(screen.getByTestId('scenario-goal'));
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'paused',
    );
    expect((screen.getByTestId('office-replay-point') as HTMLSelectElement).value).toBe('live');

    // Switching views preserves the recorded point and motion state.
    fireEvent.change(screen.getByTestId('office-replay-point'), { target: { value: '9' } });
    fireEvent.click(screen.getByTestId('view-list'));
    expect(screen.queryByTestId('task-view-office')).toBeNull();
    fireEvent.click(screen.getByTestId('view-office'));
    expect((screen.getByTestId('office-replay-point') as HTMLSelectElement).value).toBe('9');
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'paused',
    );

    // Reset scenario returns to Conversation, live and the initial motion state.
    fireEvent.click(screen.getByText('Reset scenario'));
    expect(screen.getByTestId('view-conversation').getAttribute('aria-pressed')).toBe('true');
    fireEvent.click(screen.getByTestId('view-office'));
    expect(screen.getByTestId('task-view-office').getAttribute('data-office-motion')).toBe(
      'running',
    );
    expect((screen.getByTestId('office-replay-point') as HTMLSelectElement).value).toBe('live');
  });
});
