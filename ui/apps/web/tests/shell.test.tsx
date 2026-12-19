import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import {
  ActivityPanel,
  Shell,
  StatusPill,
  defaultLayoutState,
  groupActivity,
  validateShellFixture,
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

  it('keeps accessible names on the palette family buttons when the responsive CSS hides their labels', () => {
    render(<Shell fixture={fixture} />);
    for (const [family, label] of [
      ['relay', 'Use Relay palette'],
      ['ion', 'Use Ion palette'],
      ['pulsar', 'Use Pulsar palette'],
      ['phosphor', 'Use Phosphor palette'],
    ] as const) {
      const button = screen.getByTestId(`family-${family}`);
      expect(button.getAttribute('aria-label')).toBe(label);
      expect(screen.getByRole('button', { name: label })).toBe(button);
    }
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

describe('fixture replay binding', () => {
  it('replays recorded envelopes from a saved cursor without gaps or duplicates', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('replay-probe-saved'));
    expect(screen.getByTestId('replay-success').textContent).toContain('3 events');
    expect(screen.getByTestId('replay-seq-list').textContent).toBe('2, 3, 4');
    expect(screen.getByTestId('replay-success').textContent).toContain('No gaps or duplicates');
    expect(screen.getByTestId('replay-probe-saved').getAttribute('aria-pressed')).toBe('true');
    fireEvent.click(screen.getByTestId('replay-probe-from-start'));
    expect(screen.getByTestId('replay-seq-list').textContent).toBe('1, 2, 3, 4');
  });

  it('turns every invalid cursor into a visible resync state', () => {
    render(<Shell fixture={fixture} />);
    const cases: Array<[string, string]> = [
      ['tampered', 'interface_cursor_tampered'],
      ['cross-project', 'interface_cursor_cross_project'],
      ['cross-task', 'interface_cursor_cross_task'],
      ['malformed', 'interface_cursor_malformed'],
      ['future', 'interface_cursor_future'],
      ['resync', 'interface_resync_required'],
    ];
    for (const [probe, reason] of cases) {
      fireEvent.click(screen.getByTestId(`replay-probe-${probe}`));
      expect(screen.getByTestId('replay-resync').getAttribute('data-resync-reason')).toBe(reason);
      const banner = screen.getByTestId('resync-banner');
      expect(banner.getAttribute('data-resync-reason')).toBe(reason);
      expect(banner.textContent).toContain(reason);
      expect(screen.queryByTestId('replay-success')).toBeNull();
    }
    fireEvent.click(screen.getByTestId('replay-probe-saved'));
    expect(screen.queryByTestId('resync-banner')).toBeNull();
    expect(screen.getByTestId('replay-success')).toBeTruthy();
  });

  it('preserves replay state across layout presets without storing it in layout state', () => {
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-coding'));
    fireEvent.click(screen.getByTestId('replay-probe-tampered'));
    const pendingBefore = screen.getByTestId('pending-approval').textContent;
    for (const preset of ['focus', 'control-center', 'workbench']) {
      fireEvent.click(screen.getByTestId(`layout-preset-${preset}`));
      expect(screen.getByTestId('resync-banner').getAttribute('data-resync-reason')).toBe(
        'interface_cursor_tampered',
      );
      expect(screen.getByTestId('replay-resync').getAttribute('data-resync-reason')).toBe(
        'interface_cursor_tampered',
      );
      expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);
      expect(container.textContent).not.toContain(hiddenReasoningMarker);
    }
    const stored = JSON.parse(localStorage.getItem('synapbench.shell.layout.v1') ?? '{}');
    expect(JSON.stringify(stored)).not.toContain('resync');
    expect(stored.replayState).toBeUndefined();
    expect(stored.scenarioId).toBeUndefined();

    fireEvent.click(screen.getByTestId('task-task-coding-ttl'));
    expect(screen.getByTestId('resync-banner')).toBeTruthy();
    fireEvent.click(screen.getByTestId('scenario-question'));
    expect(screen.queryByTestId('resync-banner')).toBeNull();

    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('replay-probe-tampered'));
    expect(screen.getByTestId('resync-banner')).toBeTruthy();
    fireEvent.click(screen.getByTestId('task-task-goal-verify'));
    expect(screen.queryByTestId('resync-banner')).toBeNull();
  });

  it('fails the whole scenario activity closed when a recorded task stream resyncs', () => {
    const floored = structuredClone(fixture);
    floored.scenarios[1]!.tasks[0]!.retentionFloor = 5;
    const parsed = validateShellFixture(floored);
    expect(parsed.ok).toBe(true);
    const { container } = render(<Shell fixture={parsed.ok ? parsed.value : fixture} />);
    fireEvent.click(screen.getByTestId('scenario-coding'));
    const banner = screen.getByTestId('fixture-stream-resync');
    expect(banner.getAttribute('data-resync-reason')).toBe('interface_resync_required');
    const card = screen.getByTestId('fixture-stream-resync-card');
    expect(card.getAttribute('data-resync-reason')).toBe('interface_resync_required');
    expect(screen.queryByRole('region', { name: 'Grouped activity' })).toBeNull();
    expect(screen.queryByText(/Activity \(/)).toBeNull();
    expect(screen.getByTestId('task-detail-resync')).toBeTruthy();
    expect(screen.queryByTestId('task-recorded-span')).toBeNull();
    expect(screen.getByTestId('task-detail').textContent).not.toContain('Latest recorded activity');
    expect(screen.getByTestId('task-detail').textContent).not.toContain('recorded events ·');
    expect(screen.getByTestId('task-detail').textContent).toContain('Shorten cache lifetime');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
    fireEvent.click(screen.getByTestId('replay-probe-from-start'));
    expect(screen.getByTestId('replay-resync').getAttribute('data-resync-reason')).toBe(
      'interface_resync_required',
    );
    expect(screen.queryByTestId('resync-banner')).toBeNull();
    fireEvent.click(screen.getByTestId('replay-probe-saved'));
    expect(screen.getByTestId('replay-seq-list').textContent).toBe('6, 7, 8');
  });

  it('surfaces a probe-build failure and handles an empty replay page visibly', () => {
    const brokenProbe = structuredClone(fixture);
    brokenProbe.retentionProbe.retentionFloor = 1;
    const broke = render(<Shell fixture={brokenProbe} />);
    expect(screen.getByTestId('resync-banner').getAttribute('data-resync-reason')).toBe(
      'interface_replay_stream',
    );
    expect(screen.getByTestId('replay-resync').getAttribute('data-resync-reason')).toBe(
      'interface_replay_stream',
    );
    expect(screen.queryByTestId('replay-probe-saved')).toBeNull();
    broke.unmount();

    const singleEvent = structuredClone(fixture);
    singleEvent.scenarios[0]!.tasks[0]!.events = singleEvent.scenarios[0]!.tasks[0]!.events.slice(
      0,
      1,
    );
    const parsed = validateShellFixture(singleEvent);
    expect(parsed.ok).toBe(true);
    render(<Shell fixture={parsed.ok ? parsed.value : fixture} />);
    fireEvent.click(screen.getByTestId('replay-probe-saved'));
    expect(screen.getByTestId('replay-success').textContent).toContain('0 events');
    expect(screen.getByTestId('replay-success').textContent).toContain(
      'Empty page; the supplied cursor was preserved.',
    );
  });
});

describe('shared task views in jsdom', () => {
  it('switches between conversation, list, board and timeline over the same fixture tasks', () => {
    const { container } = render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('view-conversation').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('thread')).toBeTruthy();
    expect(screen.queryByTestId('task-view-list')).toBeNull();

    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-list'));
    expect(screen.getByTestId('view-list').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('task-view-list').textContent).toContain('Tasks (2)');
    expect(screen.getByTestId('list-task-task-goal-build')).toBeTruthy();
    expect(screen.getByTestId('list-task-task-goal-verify').textContent).toContain('Blocked by');
    expect(screen.getByTestId('list-task-task-goal-verify').textContent).toContain(
      'Wait reason: Dependency',
    );
    expect(screen.queryByTestId('thread')).toBeNull();

    fireEvent.click(screen.getByTestId('view-board'));
    expect(screen.getByTestId('task-view-board')).toBeTruthy();
    expect(screen.getByTestId('board-col-unknown')).toBeTruthy();
    expect(screen.getByTestId('board-col-finished').textContent).toContain(
      'Prepare patch snapshot',
    );
    expect(screen.getByTestId('board-col-blocked').textContent).toContain(
      'Independent verification',
    );
    expect(screen.getByTestId('board-col-blocked').textContent).toContain(
      'Wait reason: Dependency',
    );
    expect(screen.getByTestId('board-col-blocked').textContent).toContain(
      'Blocked by task-goal-build',
    );

    fireEvent.click(screen.getByTestId('view-timeline'));
    const timeline = screen.getByTestId('task-view-timeline');
    expect(timeline.textContent).toContain('seq 9–12');
    expect(timeline.textContent).toContain('seq 13–14');
    expect(timeline.textContent).toContain('Latest recorded activity');
    expect(timeline.textContent).toContain('Wait reason: Dependency');

    fireEvent.click(screen.getByTestId('timeline-task-task-goal-verify'));
    expect(screen.getByTestId('task-detail').textContent).toContain('Independent verification');
    expect(screen.getByTestId('task-dependencies').textContent).toContain('task-goal-build');
    expect(screen.getByTestId('task-detail').textContent).toContain('Blocked');
    expect(screen.getByTestId('task-task-goal-verify').getAttribute('aria-current')).toBe('true');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);

    fireEvent.click(screen.getByTestId('view-conversation'));
    expect(screen.getByTestId('thread')).toBeTruthy();
  });

  it('preserves view, scenario, selected task, approval and replay across presets and scenarios', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-coding'));
    fireEvent.click(screen.getByTestId('view-list'));
    fireEvent.click(screen.getByTestId('replay-probe-saved'));
    const pendingBefore = screen.getByTestId('pending-approval').textContent;
    const detailBefore = screen.getByTestId('task-detail').textContent;
    fireEvent.click(screen.getByTestId('view-board'));
    expect(screen.getByTestId('replay-success')).toBeTruthy();
    expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);
    expect(screen.getByTestId('task-detail').textContent).toBe(detailBefore);
    fireEvent.click(screen.getByTestId('view-list'));

    for (const preset of ['focus', 'control-center', 'workbench']) {
      fireEvent.click(screen.getByTestId(`layout-preset-${preset}`));
      expect(screen.getByTestId('view-list').getAttribute('aria-pressed')).toBe('true');
      expect(screen.getByTestId('task-view-list')).toBeTruthy();
      expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);
      expect(screen.getByTestId('task-detail').textContent).toBe(detailBefore);
      expect(screen.getByTestId('replay-success')).toBeTruthy();
    }
    const stored = JSON.parse(localStorage.getItem('synapbench.shell.layout.v1') ?? '{}');
    expect(JSON.stringify(stored)).not.toContain('view');
    expect(stored.taskView).toBeUndefined();

    fireEvent.click(screen.getByTestId('scenario-question'));
    expect(screen.getByTestId('view-list').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('list-task-task-cache-question').textContent).toContain(
      'Read cache lifetime',
    );
    fireEvent.click(screen.getByTestId('layout-preset-workbench'));
    fireEvent.click(screen.getByText('Reset scenario'));
    expect(screen.getByTestId('view-conversation').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('thread')).toBeTruthy();
  });

  it('filters every task view with the shared search query and renders an explicit empty state', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-list'));
    fireEvent.change(screen.getByTestId('search-input'), { target: { value: 'verification' } });
    expect(screen.getByTestId('task-view-list').textContent).toContain('Tasks (1)');
    expect(screen.getByTestId('list-task-task-goal-verify')).toBeTruthy();
    expect(screen.queryByTestId('list-task-task-goal-build')).toBeNull();
    fireEvent.click(screen.getByTestId('view-board'));
    expect(screen.getByTestId('board-col-blocked').textContent).toContain(
      'Independent verification',
    );
    expect(screen.getByTestId('board-col-finished').textContent).toContain('No tasks.');
    fireEvent.click(screen.getByTestId('view-timeline'));
    expect(screen.getByTestId('timeline-task-task-goal-verify')).toBeTruthy();
    expect(screen.queryByTestId('timeline-task-task-goal-build')).toBeNull();
    fireEvent.change(screen.getByTestId('search-input'), { target: { value: 'no-such-task' } });
    expect(screen.getByTestId('task-view-timeline').textContent).toContain('No matching tasks.');
    fireEvent.click(screen.getByTestId('view-board'));
    expect(screen.getByTestId('task-view-board').textContent).toContain('No matching tasks.');
    expect(screen.queryByTestId('board-col-finished')).toBeNull();
    fireEvent.click(screen.getByTestId('view-list'));
    expect(screen.getByTestId('task-view-list').textContent).toContain('No matching tasks.');
  });

  it('shows unknown statuses in the explicit unknown board column and stays read-only', () => {
    const unknownFixture = structuredClone(fixture);
    unknownFixture.scenarios[1]!.tasks[0]!.status = 'invented';
    const parsed = validateShellFixture(unknownFixture);
    expect(parsed.ok).toBe(true);
    const { container } = render(<Shell fixture={parsed.ok ? parsed.value : fixture} />);
    fireEvent.click(screen.getByTestId('scenario-coding'));
    fireEvent.click(screen.getByTestId('view-board'));
    const unknownColumn = screen.getByTestId('board-col-unknown');
    expect(unknownColumn.textContent).toContain('Shorten cache lifetime');
    expect(unknownColumn.textContent).toContain('Unknown status');
    for (const view of ['list', 'board', 'timeline'] as const) {
      fireEvent.click(screen.getByTestId(`view-${view}`));
      expect(
        screen.queryAllByRole('button', {
          name: /^(approve|deny|pause|stop|cancel|steer|retry|reorder|reassign)/i,
        }),
      ).toHaveLength(0);
      expect(container.textContent).not.toContain(hiddenReasoningMarker);
    }
  });
});
