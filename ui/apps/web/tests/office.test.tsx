import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { Shell, validateShellFixture } from '@synapbench/design-system';
import { fixture, hiddenReasoningMarker } from '../src/fixtures';

afterEach(() => {
  cleanup();
  localStorage.clear();
});

const AUTHORITY_BUTTONS =
  /^(approve|deny|pause|stop|cancel|resume|steer|retry|reorder|reassign|inspect|follow|replay)\b/i;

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

    expect(screen.queryAllByRole('button', { name: AUTHORITY_BUTTONS })).toHaveLength(0);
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
    expect(screen.queryAllByRole('button', { name: AUTHORITY_BUTTONS })).toHaveLength(0);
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
});
