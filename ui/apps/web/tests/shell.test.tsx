import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import {
  ActivityPanel,
  Shell,
  StatusPill,
  defaultLayoutState,
  groupActivity,
} from '@synapbench/design-system';
import { fixture, hiddenReasoningMarker } from '../src/fixtures';

afterEach(() => {
  cleanup();
  localStorage.clear();
});

describe('fixture contract', () => {
  it('validates the app fixture and keeps every scenario on the shared model', () => {
    expect(fixture.label).toBe('Local simulation');
    expect(fixture.scenarios.map((scenario) => scenario.id)).toEqual([
      'question',
      'coding',
      'goal',
    ]);
    const seqs = fixture.scenarios.flatMap((scenario) =>
      scenario.tasks.flatMap((task) => task.events.map((event) => event.seq)),
    );
    expect(new Set(seqs).size).toBe(seqs.length);
    expect(Math.min(...seqs)).toBe(1);
    expect(fixture.scenarios[1]?.pendingApproval?.state).toBe('pending');
    expect(fixture.scenarios[2]?.dependencies).toEqual([
      { fromTaskId: 'task-goal-build', toTaskId: 'task-goal-verify', satisfied: false },
    ]);
  });

  it('contains a hidden reasoning probe that grouped activity never renders', () => {
    const allEvents = fixture.scenarios.flatMap((scenario) =>
      scenario.tasks.flatMap((task) => task.events),
    );
    expect(JSON.stringify(allEvents)).toContain(hiddenReasoningMarker);
    const groups = groupActivity(allEvents);
    expect(JSON.stringify(groups)).not.toContain(hiddenReasoningMarker);
  });
});

describe('status pills and grouped activity components', () => {
  it('renders icon and text for known statuses and an explicit unknown state', () => {
    const { container } = render(<StatusPill status="waiting_for_approval" />);
    expect(screen.getByText('Waiting for approval')).toBeTruthy();
    expect(container.querySelector('.ph')).not.toBeNull();
    expect(container.querySelector('.sb-pill')?.getAttribute('aria-hidden')).toBeNull();

    const unknown = render(<StatusPill status="invented" />);
    expect(unknown.getByText('Unknown status')).toBeTruthy();
    expect(unknown.container.querySelector('[data-unknown="true"]')).not.toBeNull();

    const waitingReason = render(<StatusPill status="waiting" waitReason="quota" />);
    expect(waitingReason.getByText('Waiting for quota')).toBeTruthy();
    const unknownReason = render(<StatusPill status="waiting" waitReason="future" />);
    expect(unknownReason.getByText('Waiting for unknown reason')).toBeTruthy();
  });

  it('renders grouped activity with one grouped status announcement', () => {
    const scenario = fixture.scenarios[1]!;
    const groups = groupActivity(scenario.tasks.flatMap((task) => task.events));
    const { container } = render(<ActivityPanel groups={groups} />);
    expect(screen.getByText('Activity (4)')).toBeTruthy();
    expect(screen.getAllByText('Status: Waiting for approval').length).toBeGreaterThan(0);
    expect(container.querySelector('h4.sb-group-head')).not.toBeNull();
    const status = screen.getByRole('status');
    expect(status.getAttribute('aria-live')).toBe('polite');
    expect(status.textContent).toContain('Activity updated: 4 recorded events in 1 tasks');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });
});

describe('shell structure in jsdom', () => {
  it('switches layout presets without changing the active scenario or pending approval', () => {
    const { container } = render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    expect(root.getAttribute('data-layout')).toBe('workbench');
    expect(root.getAttribute('data-family')).toBe('relay');
    expect(root.getAttribute('data-resolved')).toBe('dark');
    expect(screen.getByTestId('simulation-tag').textContent).toContain('Local simulation');

    fireEvent.click(screen.getByTestId('scenario-coding'));
    const pendingBefore = screen.getByTestId('pending-approval').textContent;
    const titleBefore = container.querySelector('.sb-conv-title')?.textContent;

    fireEvent.click(screen.getByTestId('layout-preset-focus'));
    expect(root.getAttribute('data-layout')).toBe('focus');
    expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);
    expect(container.querySelector('.sb-conv-title')?.textContent).toBe(titleBefore);

    fireEvent.click(screen.getByTestId('layout-preset-control-center'));
    expect(root.getAttribute('data-layout')).toBe('control-center');
    expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('applies palette, appearance and only the interactive custom accent', () => {
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    const liveBefore = root.style.getPropertyValue('--live');
    fireEvent.click(screen.getByTestId('family-pulsar'));
    expect(root.getAttribute('data-family')).toBe('pulsar');
    expect(root.style.getPropertyValue('--accent')).toBe('#C6A1FF');
    fireEvent.click(screen.getByTestId('appearance-light'));
    expect(root.getAttribute('data-resolved')).toBe('light');
    expect(root.style.getPropertyValue('--accent')).toBe('#6622C9');
    const livePulsarLight = root.style.getPropertyValue('--live');

    const input = screen.getByTestId('accent-input');
    fireEvent.change(input, { target: { value: '#EEEEEE' } });
    expect(screen.getByTestId('accent-message').textContent).toContain('interface_accent_contrast');
    expect((screen.getByTestId('accent-apply') as HTMLButtonElement).disabled).toBe(true);

    fireEvent.change(input, { target: { value: '#7A2FBF' } });
    expect(screen.getByTestId('accent-message').textContent).toContain('AA check passed');
    fireEvent.click(screen.getByTestId('accent-apply'));
    expect(root.style.getPropertyValue('--accent')).toBe('#7A2FBF');
    expect(root.style.getPropertyValue('--live')).toBe(livePulsarLight);
    expect(livePulsarLight).not.toBe(liveBefore);

    fireEvent.click(screen.getByTestId('accent-clear'));
    expect(root.style.getPropertyValue('--accent')).toBe('#6622C9');
  });

  it('falls back to the family accent when a stored custom accent fails contrast', () => {
    const base = JSON.parse(JSON.stringify(defaultLayoutState())) as Record<string, unknown>;
    base.customAccent = '#223355';
    localStorage.setItem('synapbench.shell.layout.v1', JSON.stringify(base));
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    expect(screen.getByTestId('accent-notice').textContent).toContain('interface_accent_contrast');
    expect(root.style.getPropertyValue('--accent')).toBe('#78B5FF');
  });

  it('collapses panels, persists layout state and rejects conflicting shortcuts', () => {
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    const nav = screen.getByTestId('project-nav');
    expect(nav.hidden).toBe(false);
    fireEvent.click(screen.getByTestId('toggle-left'));
    expect(nav.hidden).toBe(true);
    expect(screen.getByTestId('toggle-left').getAttribute('aria-expanded')).toBe('false');

    const stored = JSON.parse(localStorage.getItem('synapbench.shell.layout.v1') ?? '{}');
    expect(stored.panels.leftCollapsed).toBe(true);
    expect(stored.scenarioId).toBeUndefined();
    expect(stored.pendingApproval).toBeUndefined();

    fireEvent.keyDown(window, { key: 'f', ctrlKey: true, shiftKey: true });
    expect(nav.hidden).toBe(false);
    expect(document.activeElement).toBe(screen.getByTestId('search-input'));
    fireEvent.click(screen.getByTestId('toggle-left'));
    expect(nav.hidden).toBe(true);

    const shortcut = screen.getByTestId('shortcut-input-toggleInspector');
    fireEvent.change(shortcut, { target: { value: 'Ctrl+B' } });
    fireEvent.blur(shortcut);
    expect(screen.getByTestId('shortcut-message').textContent).toContain(
      'interface_shortcut_conflict',
    );

    fireEvent.change(shortcut, { target: { value: 'Alt+J' } });
    fireEvent.keyDown(shortcut, { key: 'Enter' });
    expect(screen.queryByTestId('shortcut-message')).toBeNull();
    const updated = JSON.parse(localStorage.getItem('synapbench.shell.layout.v1') ?? '{}');
    expect(updated.shortcuts.toggleInspector).toBe('Alt+J');

    const inspector = screen.getByTestId('inspector');
    expect(inspector.hidden).toBe(false);
    fireEvent.keyDown(window, { key: 'j', altKey: true });
    expect(inspector.hidden).toBe(true);
    fireEvent.keyDown(window, { key: 'j', altKey: true });
    expect(inspector.hidden).toBe(false);
    fireEvent.click(screen.getByTestId('layout-preset-focus'));
    expect(root.getAttribute('data-layout')).toBe('focus');
  });

  it('opens the command palette, filters commands and keeps Esc to dismissal', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-coding'));
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const dialog = screen.getByRole('dialog', { name: 'Command palette' });
    const input = within(dialog).getByLabelText('Filter commands') as HTMLInputElement;
    expect(document.activeElement).toBe(input);
    fireEvent.change(input, { target: { value: 'Focus' } });
    expect(within(dialog).getAllByRole('option').length).toBeGreaterThan(0);
    expect(within(dialog).getByText('Switch layout to Focus')).toBeTruthy();
    fireEvent.keyDown(input, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.getByTestId('pending-approval').textContent).toContain('Fixture request');

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const reopen = screen.getByRole('dialog', { name: 'Command palette' });
    const reopenInput = within(reopen).getByLabelText('Filter commands');
    fireEvent.change(reopenInput, { target: { value: 'Focus' } });
    fireEvent.keyDown(reopenInput, { key: 'Enter' });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.getByTestId('shell-root').getAttribute('data-layout')).toBe('focus');
    expect(screen.getByTestId('pending-approval').textContent).toContain('Fixture request');
  });
});
