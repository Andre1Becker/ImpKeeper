import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import {
  ActivityPanel,
  Shell,
  StatusPill,
  SURFACING_HYSTERESIS_MS,
  defaultLayoutState,
  groupActivity,
  validateShellFixture,
  type AnalyticsReadModel,
  type SchedulerReadModel,
  type OptimizationReadModel,
} from '@impkeeper/design-system';
import { fixture, hiddenReasoningMarker } from '../src/fixtures';
import { clickSetting, closeSettings, openSettings } from './settings';

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
});

describe('fixture contract', () => {
  it('validates the app fixture and keeps every scenario on the shared model', () => {
    expect(fixture.label).toBe('Local simulation');
    expect(fixture.scenarios.map((scenario) => scenario.id)).toEqual([
      'question',
      'coding',
      'goal',
      'eta',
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
    openSettings();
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
    clickSetting('family-pulsar');
    expect(root.getAttribute('data-family')).toBe('pulsar');
    expect(root.style.getPropertyValue('--accent')).toBe('#C6A1FF');
    clickSetting('appearance-light');
    expect(root.getAttribute('data-resolved')).toBe('light');
    expect(root.style.getPropertyValue('--accent')).toBe('#6622C9');
    const livePulsarLight = root.style.getPropertyValue('--live');

    openSettings();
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
    localStorage.setItem('impkeeper.shell.layout.v1', JSON.stringify(base));
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    expect(screen.getByTestId('accent-notice').textContent).toContain('interface_accent_contrast');
    expect(root.style.getPropertyValue('--accent')).toBe('#78B5FF');
  });

  it('migrates legacy synapbench.shell.layout.v1 state into impkeeper.shell.layout.v1 on mount', () => {
    const legacy = { ...defaultLayoutState(), preset: 'focus' as const };
    localStorage.setItem('synapbench.shell.layout.v1', JSON.stringify(legacy));
    render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('layout-preset-focus').getAttribute('aria-pressed')).toBe('true');
    expect(localStorage.getItem('synapbench.shell.layout.v1')).toBeNull();
    const stored = JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}') as {
      preset?: string;
    };
    expect(stored.preset).toBe('focus');
  });

  it('collapses panels, persists layout state and rejects conflicting shortcuts', () => {
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    const nav = screen.getByTestId('project-nav');
    expect(nav.hidden).toBe(false);
    fireEvent.click(screen.getByTestId('toggle-left'));
    expect(nav.hidden).toBe(true);
    expect(screen.getByTestId('toggle-left').getAttribute('aria-expanded')).toBe('false');

    const stored = JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}');
    expect(stored.panels.leftCollapsed).toBe(true);
    expect(stored.scenarioId).toBeUndefined();
    expect(stored.pendingApproval).toBeUndefined();

    fireEvent.keyDown(window, { key: 'f', ctrlKey: true, shiftKey: true });
    expect(nav.hidden).toBe(false);
    expect(document.activeElement).toBe(screen.getByTestId('search-input'));
    fireEvent.click(screen.getByTestId('toggle-left'));
    expect(nav.hidden).toBe(true);

    openSettings('shortcuts');
    const shortcut = screen.getByTestId('shortcut-input-toggleInspector');
    fireEvent.change(shortcut, { target: { value: 'Ctrl+B' } });
    fireEvent.blur(shortcut);
    expect(screen.getByTestId('shortcut-message').textContent).toContain(
      'interface_shortcut_conflict',
    );

    fireEvent.change(shortcut, { target: { value: 'Alt+J' } });
    fireEvent.keyDown(shortcut, { key: 'Enter' });
    expect(screen.queryByTestId('shortcut-message')).toBeNull();
    const updated = JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}');
    expect(updated.shortcuts.toggleInspector).toBe('Alt+J');

    closeSettings();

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
    const stored = JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}');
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
    const stored = JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}');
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

describe('orchestrator views in jsdom', () => {
  it('renders graph layers, agent assignments and the derived goal state read-only', () => {
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-graph'));
    expect(screen.getByTestId('view-graph').getAttribute('aria-pressed')).toBe('true');
    const graph = screen.getByTestId('task-view-graph');
    expect(graph.textContent).toContain('Dependency graph');
    expect(graph.textContent).toContain('Recorded dependencies only');
    const layerIds = Array.from(graph.querySelectorAll('[data-testid^="graph-layer-"]')).map(
      (node) => node.getAttribute('data-testid'),
    );
    expect(layerIds).toEqual(['graph-layer-0', 'graph-layer-1']);
    expect(screen.getByTestId('graph-layer-0').textContent).toContain('Prepare patch snapshot');
    expect(screen.getByTestId('graph-layer-1').textContent).toContain('Independent verification');
    expect(screen.getByTestId('graph-edge-0').textContent).toContain('task-goal-build');
    expect(screen.getByTestId('graph-edge-0').textContent).toContain('task-goal-verify');
    expect(screen.getByTestId('graph-edge-0').textContent).toContain('Blocked');
    expect(
      screen.getByTestId('graph-edge-0').querySelector('.ph')?.getAttribute('aria-hidden'),
    ).toBe('true');

    fireEvent.click(screen.getByTestId('graph-node-task-goal-verify'));
    expect(screen.getByTestId('graph-node-task-goal-verify').getAttribute('aria-current')).toBe(
      'true',
    );
    expect(screen.getByTestId('task-detail').textContent).toContain('Independent verification');
    fireEvent.click(screen.getByTestId('graph-edge-from-0'));
    expect(screen.getByTestId('graph-edge-from-0').getAttribute('aria-current')).toBe('true');
    expect(screen.getByTestId('task-detail').textContent).toContain('Prepare patch snapshot');

    expect(
      screen.queryAllByRole('button', {
        name: /^(approve|deny|pause|stop|cancel|steer|retry|reorder|reassign|inspect|follow)/i,
      }),
    ).toHaveLength(0);
    expect(container.textContent).not.toContain(hiddenReasoningMarker);

    fireEvent.click(screen.getByTestId('view-agents'));
    expect(screen.getByTestId('task-view-agents').textContent).toContain('Agents');
    expect(screen.getByTestId('agent-agent-builder').textContent).toContain('Builder');
    expect(screen.getByTestId('agent-agent-builder').textContent).toContain(
      'Prepare patch snapshot',
    );
    expect(screen.getByTestId('agent-agent-verifier').textContent).toContain('Verifier');
    expect(screen.getByTestId('agent-agent-verifier').textContent).toContain(
      'Independent verification',
    );
    expect(screen.getByTestId('agent-unassigned').textContent).toContain('Unassigned tasks (0)');
    expect(screen.getByTestId('agent-unassigned').textContent).toContain('No unassigned tasks.');
    fireEvent.click(screen.getByTestId('agent-task-agent-builder-task-goal-build'));
    expect(screen.getByTestId('task-detail').textContent).toContain('Prepare patch snapshot');

    fireEvent.click(screen.getByTestId('view-goals'));
    expect(screen.getByTestId('goal-title').textContent).toBe('Verify the cache change');
    expect(screen.getByTestId('goal-state').getAttribute('data-state')).toBe('blocked');
    expect(screen.getByTestId('goal-state').textContent).toContain('Blocked');
    expect(screen.getByTestId('goal-state').querySelector('.ph')?.getAttribute('aria-hidden')).toBe(
      'true',
    );
    expect(screen.getByTestId('goal-counts').textContent).toBe('2 tasks · 1 completed · 1 blocked');
    expect(screen.getByTestId('goal-task-task-goal-verify').textContent).toContain(
      'Blocked by task-goal-build',
    );
    fireEvent.click(screen.getByTestId('goal-task-task-goal-verify'));
    expect(screen.getByTestId('goal-task-task-goal-verify').getAttribute('aria-current')).toBe(
      'true',
    );
    expect(screen.getByTestId('task-detail').textContent).toContain('Independent verification');
    expect(
      screen.queryAllByRole('button', {
        name: /^(approve|deny|pause|stop|cancel|steer|retry|reorder|reassign|inspect|follow)/i,
      }),
    ).toHaveLength(0);
    expect(container.textContent).not.toContain(hiddenReasoningMarker);

    fireEvent.click(screen.getByText('Reset scenario'));
    expect(screen.getByTestId('view-conversation').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('thread')).toBeTruthy();
  });

  it('shows explicit empty states for absent agents, empty filters and cycles', () => {
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-question'));
    fireEvent.click(screen.getByTestId('view-agents'));
    expect(screen.getByTestId('agents-empty').textContent).toBe('No recorded agent assignments.');
    expect(screen.queryByTestId('agent-unassigned')).toBeNull();
    expect(screen.getByTestId('task-view-agents').textContent).not.toContain(hiddenReasoningMarker);
    fireEvent.click(screen.getByTestId('view-graph'));
    expect(screen.getByTestId('task-view-graph').textContent).not.toContain(hiddenReasoningMarker);
    expect(screen.getByTestId('task-view-graph').textContent).toContain('Read cache lifetime');

    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.change(screen.getByTestId('search-input'), { target: { value: 'no-such-task' } });
    for (const view of ['graph', 'agents', 'goals'] as const) {
      fireEvent.click(screen.getByTestId(`view-${view}`));
      expect(screen.getByTestId(`task-view-${view}`).textContent).toContain('No matching tasks.');
    }
    expect(screen.queryByTestId('graph-layers')).toBeNull();
    expect(screen.queryByTestId('agent-agent-builder')).toBeNull();

    const cyclic = structuredClone(fixture);
    cyclic.scenarios[2]!.dependencies.push({
      fromTaskId: 'task-goal-verify',
      toTaskId: 'task-goal-build',
      satisfied: false,
    });
    const parsed = validateShellFixture(cyclic);
    expect(parsed.ok).toBe(true);
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
    cleanup();
    render(<Shell fixture={parsed.ok ? parsed.value : fixture} />);
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-graph'));
    const alert = screen.getByTestId('graph-cycle');
    expect(alert.getAttribute('role')).toBe('alert');
    expect(alert.textContent).toContain('Recorded dependency cycle');
    expect(screen.queryByTestId('graph-layers')).toBeNull();
    expect(screen.queryByTestId('graph-edge-0')).toBeNull();
    expect(screen.queryByTestId('task-view-graph')?.textContent).not.toContain('Layer 0');
  });

  it('replaces the new views with the visible resync state when the recorded stream fails', () => {
    const broken = structuredClone(fixture);
    const events = broken.scenarios[0]!.tasks[0]!.events;
    events[1]!.seq = events[0]!.seq;
    const { container } = render(<Shell fixture={broken} />);
    fireEvent.click(screen.getByTestId('view-graph'));
    expect(screen.getByTestId('fixture-stream-resync-card')).toBeTruthy();
    expect(screen.queryByTestId('task-view-graph')).toBeNull();
    fireEvent.click(screen.getByTestId('view-agents'));
    expect(screen.getByTestId('fixture-stream-resync-card')).toBeTruthy();
    expect(screen.queryByTestId('task-view-agents')).toBeNull();
    fireEvent.click(screen.getByTestId('view-goals'));
    expect(screen.getByTestId('fixture-stream-resync-card')).toBeTruthy();
    expect(screen.queryByTestId('task-view-goals')).toBeNull();
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('renders a non-empty unassigned group for tasks without a recorded agent', () => {
    const partial = structuredClone(fixture);
    partial.scenarios[2]!.agents = [
      { id: 'agent-builder', name: 'Builder', taskIds: ['task-goal-build'] },
    ];
    const parsed = validateShellFixture(partial);
    expect(parsed.ok).toBe(true);
    render(<Shell fixture={parsed.ok ? parsed.value : fixture} />);
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-agents'));
    expect(screen.getByTestId('agent-agent-builder').textContent).toContain(
      'Prepare patch snapshot',
    );
    expect(screen.queryByTestId('agent-agent-verifier')).toBeNull();
    const unassigned = screen.getByTestId('agent-unassigned');
    expect(unassigned.textContent).toContain('Unassigned tasks (1)');
    fireEvent.click(screen.getByTestId('agent-unassigned-task-goal-verify'));
    expect(
      screen.getByTestId('agent-unassigned-task-goal-verify').getAttribute('aria-current'),
    ).toBe('true');
    expect(screen.getByTestId('task-detail').textContent).toContain('Independent verification');
    expect(
      screen.queryAllByRole('button', {
        name: /^(approve|deny|pause|stop|cancel|steer|retry|reorder|reassign|inspect|follow)/i,
      }),
    ).toHaveLength(0);
  });

  it('preserves a new view across layout presets and scenario changes without changing authority', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-coding'));
    fireEvent.click(screen.getByTestId('view-goals'));
    const pendingBefore = screen.getByTestId('pending-approval').textContent;
    for (const preset of ['focus', 'control-center', 'workbench']) {
      fireEvent.click(screen.getByTestId(`layout-preset-${preset}`));
      expect(screen.getByTestId('view-goals').getAttribute('aria-pressed')).toBe('true');
      expect(screen.getByTestId('task-view-goals')).toBeTruthy();
      expect(screen.getByTestId('pending-approval').textContent).toBe(pendingBefore);
    }
    expect(screen.getByTestId('goal-state').getAttribute('data-state')).toBe('in_progress');
    fireEvent.click(screen.getByTestId('scenario-goal'));
    expect(screen.getByTestId('view-goals').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('goal-state').getAttribute('data-state')).toBe('blocked');
    fireEvent.click(screen.getByTestId('view-graph'));
    fireEvent.click(screen.getByTestId('scenario-question'));
    expect(screen.getByTestId('view-graph').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('graph-layer-0').textContent).toContain('Read cache lifetime');
    expect(screen.getByTestId('graph-edges').textContent).toContain('No recorded dependencies.');
  });
});

describe('ETA presentation in jsdom', () => {
  const ZONE = 'Asia/Kolkata';
  const EXPECTED_LINES: Record<string, string> = {
    'task-eta-deadline': 'ETA ca. 06:10 · Under 4 hours',
    'task-eta-unknown': 'ETA unknown',
    'task-eta-quota': 'No ETA while waiting for quota',
    'task-eta-resumed': 'ETA ca. 06:20 · Under 4 hours',
    'task-eta-paused': 'No ETA while paused',
  };

  function openEtaScenario(view: 'list' | 'board' | 'timeline') {
    const rendered = render(<Shell fixture={fixture} timeZone={ZONE} />);
    fireEvent.click(screen.getByTestId('scenario-eta'));
    fireEvent.click(screen.getByTestId(`view-${view}`));
    return rendered;
  }

  it('renders identical ETA lines across list, board and timeline and in the inspector', () => {
    for (const view of ['list', 'board', 'timeline'] as const) {
      const { container, unmount } = openEtaScenario(view);
      for (const [taskId, expected] of Object.entries(EXPECTED_LINES)) {
        const line = screen.getByTestId(`eta-${taskId}`);
        expect(line.textContent, `${view} ${taskId}`).toContain(expected);
      }
      expect(container.textContent).not.toContain(hiddenReasoningMarker);
      unmount();
    }
    openEtaScenario('list');
    fireEvent.click(screen.getByTestId('list-task-task-eta-deadline'));
    const inspector = screen.getByTestId('eta-detail');
    expect(inspector.getAttribute('data-eta')).toBe('estimate');
    expect(screen.getByTestId('eta-primary').textContent).toBe('ca. 06:10');
    expect(screen.getByTestId('eta-source').textContent).toBe('Deadline');
    expect(screen.getByTestId('eta-stage').textContent).toBe('Under 4 hours');
    expect(screen.getByTestId('eta-window').textContent).toBe(
      'Latest bound 06:08 · no lower bound recorded',
    );
    expect(screen.getByTestId('eta-zone').textContent).toBe(ZONE);
    expect(screen.queryByTestId('eta-sample')).toBeNull();
    fireEvent.click(screen.getByTestId('list-task-task-eta-resumed'));
    expect(screen.getByTestId('eta-primary').textContent).toBe('ca. 06:20');
  });

  it('uses only the latest task-scope value and keeps unknown, never zero or a placeholder', () => {
    openEtaScenario('list');
    // The attempt-scope event of the deadline task must not replace the task value.
    // The attempt-scope value would render as 07:20 in this time zone.
    expect(screen.getByTestId('eta-task-eta-deadline').textContent).not.toContain('07:20');
    expect(screen.getByTestId('eta-task-eta-deadline').textContent).toContain('ca. 06:10');
    fireEvent.click(screen.getByTestId('list-task-task-eta-unknown'));
    expect(screen.getByTestId('eta-detail').getAttribute('data-eta')).toBe('unknown');
    expect(screen.getByTestId('eta-primary').textContent).toBe('ETA unknown');
    const line = screen.getByTestId('eta-task-eta-unknown').textContent ?? '';
    expect(line).toContain('ETA unknown');
    expect(line).not.toMatch(/\b0\b|--|n\/a|ca\./i);
    expect(screen.queryByTestId('eta-relative')).toBeNull();
  });

  it('shows the wait or pause reason instead of an ETA and keeps a known quota reset separate', () => {
    openEtaScenario('list');
    fireEvent.click(screen.getByTestId('list-task-task-eta-quota'));
    const detail = screen.getByTestId('eta-detail');
    expect(detail.getAttribute('data-eta')).toBe('suppressed');
    expect(screen.getByTestId('eta-primary').textContent).toBe('No ETA while waiting for quota');
    expect(detail.textContent).toContain('Wait reason: Quota');
    expect(screen.getByTestId('eta-quota-reset').textContent).toContain('Known reset at 07:06');
    expect(screen.getByTestId('eta-reset-task-eta-quota').textContent).toBe('Known reset at 07:06');
    expect(screen.getByTestId('eta-task-eta-quota').textContent).not.toContain('ca.');
    expect(screen.queryByTestId('eta-relative')).toBeNull();
    fireEvent.click(screen.getByTestId('list-task-task-eta-paused'));
    expect(screen.getByTestId('eta-primary').textContent).toBe('No ETA while paused');
    expect(screen.queryByTestId('eta-quota-reset')).toBeNull();
    expect(screen.queryByTestId('eta-agent-hint')).toBeNull();
  });

  it('keeps the agent estimate inspector-only and never as the primary value', () => {
    for (const view of ['list', 'board', 'timeline'] as const) {
      const { unmount } = openEtaScenario(view);
      const surface = screen.getByTestId(`task-view-${view}`).textContent ?? '';
      expect(surface).not.toContain('Agent estimate');
      expect(surface).not.toContain('fixture-model');
      unmount();
    }
    openEtaScenario('list');
    fireEvent.click(screen.getByTestId('list-task-task-eta-deadline'));
    const hint = screen.getByTestId('eta-agent-hint').textContent ?? '';
    expect(hint).toContain('Agent estimate (advisory): about 25 min when recorded');
    expect(hint).toContain('fixture-model:1');
    expect(hint).toContain('attempt 1');
    expect(hint).toContain('does not replace the value above');
    expect(screen.getByTestId('eta-primary').textContent).toBe('ca. 06:10');
    expect(screen.getByTestId('status-bar').textContent).not.toContain('fixture-model');
  });

  it('has no percent bar, progress element, approximation symbol, status-bar field or authority control', () => {
    for (const view of ['list', 'board', 'timeline'] as const) {
      const { container, unmount } = openEtaScenario(view);
      expect(container.querySelectorAll('progress, meter, [role="progressbar"]')).toHaveLength(0);
      for (const element of container.querySelectorAll('[data-eta]')) {
        expect(element.textContent ?? '').not.toMatch(/[~≈%]/);
      }
      expect(screen.getByTestId('status-bar').textContent).not.toMatch(/ETA|ca\./);
      expect(screen.getByTestId('status-bar').querySelector('[data-eta]')).toBeNull();
      expect(within(screen.getByTestId('eta-detail')).queryAllByRole('button')).toHaveLength(0);
      expect(container.querySelector('[data-testid*="bubble" i]')).toBeNull();
      unmount();
    }
  });

  it('keeps the activity feed free of ETA values', () => {
    render(<Shell fixture={fixture} timeZone={ZONE} />);
    fireEvent.click(screen.getByTestId('scenario-eta'));
    fireEvent.click(screen.getByTestId('task-task-eta-deadline'));
    const activity = screen.getByRole('region', { name: 'Grouped activity' }).textContent ?? '';
    expect(activity).toContain('ETA updated');
    expect(activity).not.toMatch(/ca\.|06:|about \d+ min/);
  });

  it('counts the remaining time down on the client clock without any request', () => {
    vi.useFakeTimers();
    const fetchSpy = vi.fn();
    vi.stubGlobal('fetch', fetchSpy);
    try {
      render(<Shell fixture={fixture} timeZone={ZONE} />);
      fireEvent.click(screen.getByTestId('scenario-eta'));
      fireEvent.click(screen.getByTestId('view-list'));
      fireEvent.click(screen.getByTestId('list-task-task-eta-deadline'));
      const primaryBefore = screen.getByTestId('eta-primary').textContent;
      expect(screen.getByTestId('eta-relative').textContent).toBe('about 51 min left');
      act(() => {
        vi.advanceTimersByTime(300_000);
      });
      expect(screen.getByTestId('eta-relative').textContent).toBe('about 46 min left');
      expect(screen.getByTestId('eta-primary').textContent).toBe(primaryBefore);
      act(() => {
        vi.advanceTimersByTime(3_600_000);
      });
      expect(screen.getByTestId('eta-relative').textContent).toBe(
        'Estimated time reached; waiting for the next recorded update',
      );
      expect(screen.getByTestId('eta-primary').textContent).toBe('ca. 06:10');
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(screen.getByTestId('eta-relative').getAttribute('aria-live')).toBeNull();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('suppresses recorded ETA values while resync is required', () => {
    const floored = structuredClone(fixture);
    floored.scenarios[3]!.tasks[0]!.retentionFloor = 18;
    const parsed = validateShellFixture(floored);
    expect(parsed.ok).toBe(true);
    const { container } = render(
      <Shell fixture={parsed.ok ? parsed.value : fixture} timeZone={ZONE} />,
    );
    fireEvent.click(screen.getByTestId('scenario-eta'));
    expect(screen.getByTestId('fixture-stream-resync-card')).toBeTruthy();
    expect(screen.getByTestId('eta-detail').getAttribute('data-eta')).toBe('resync');
    expect(screen.getByTestId('eta-detail-resync')).toBeTruthy();
    expect(screen.queryByTestId('eta-primary')).toBeNull();
    expect(screen.queryByTestId('eta-agent-hint')).toBeNull();
    expect(screen.queryByTestId('eta-relative')).toBeNull();
    // No ETA line survives in any of the task views while resync is required.
    for (const view of ['list', 'board', 'timeline'] as const) {
      fireEvent.click(screen.getByTestId(`view-${view}`));
      expect(screen.queryByTestId(`task-view-${view}`)).toBeNull();
      expect(screen.queryByTestId('eta-task-eta-deadline')).toBeNull();
      expect(screen.getByTestId('fixture-stream-resync-card')).toBeTruthy();
    }
    expect(container.querySelector('.sb-eta-line')).toBeNull();
  });

  it('suppresses the inspector ETA while the replay probe of the selected task requires resync', () => {
    render(<Shell fixture={fixture} timeZone={ZONE} />);
    fireEvent.click(screen.getByTestId('scenario-eta'));
    fireEvent.click(screen.getByTestId('view-list'));
    fireEvent.click(screen.getByTestId('list-task-task-eta-deadline'));
    expect(screen.getByTestId('eta-primary').textContent).toBe('ca. 06:10');
    // The recorded stream is intact, so the list line stays; the inspector value
    // is suppressed because the selected task's replay probe failed closed.
    fireEvent.click(screen.getByTestId('replay-probe-tampered'));
    expect(screen.getByTestId('resync-banner').getAttribute('data-resync-reason')).toBe(
      'interface_cursor_tampered',
    );
    expect(screen.getByTestId('eta-detail').getAttribute('data-eta')).toBe('resync');
    expect(screen.getByTestId('eta-detail-resync')).toBeTruthy();
    expect(screen.queryByTestId('eta-primary')).toBeNull();
    expect(screen.queryByTestId('eta-relative')).toBeNull();
    expect(screen.queryByTestId('eta-agent-hint')).toBeNull();
    expect(screen.getByTestId('eta-task-eta-deadline').textContent).toContain('ca. 06:10');
    fireEvent.click(screen.getByTestId('replay-probe-saved'));
    expect(screen.getByTestId('eta-detail').getAttribute('data-eta')).toBe('estimate');
    expect(screen.getByTestId('eta-primary').textContent).toBe('ca. 06:10');
  });

  it('shows no resume note or wait reason for terminal tasks and only a real quota wait reset', () => {
    const terminal = structuredClone(fixture);
    const etaScenario = terminal.scenarios[3]!;
    const completed = etaScenario.tasks[0]!;
    completed.status = 'completed';
    completed.waitReason = null;
    completed.nextEligibleAt = 1_768_009_017;
    const failedQuota = etaScenario.tasks[1]!;
    failedQuota.status = 'failed';
    failedQuota.waitReason = 'quota';
    failedQuota.nextEligibleAt = 1_768_009_017;
    const approval = etaScenario.tasks[2]!;
    approval.status = 'waiting_for_approval';
    approval.waitReason = 'approval';
    approval.nextEligibleAt = 1_768_009_017;
    const paused = etaScenario.tasks[4]!;
    paused.nextEligibleAt = 1_768_009_017;
    const parsed = validateShellFixture(terminal);
    expect(parsed.ok).toBe(true);
    render(<Shell fixture={parsed.ok ? parsed.value : fixture} timeZone={ZONE} />);
    fireEvent.click(screen.getByTestId('scenario-eta'));
    fireEvent.click(screen.getByTestId('view-list'));

    fireEvent.click(screen.getByTestId('list-task-task-eta-deadline'));
    expect(screen.getByTestId('eta-primary').textContent).toBe('No ETA: task is completed');
    expect(screen.getByTestId('eta-detail').textContent).not.toContain('after resume');
    expect(screen.queryByTestId('eta-resume-note')).toBeNull();
    expect(screen.getByTestId('eta-detail').textContent).not.toContain('Wait reason');
    expect(screen.queryByTestId('eta-quota-reset')).toBeNull();
    expect(screen.queryByTestId('eta-reset-task-eta-deadline')).toBeNull();

    fireEvent.click(screen.getByTestId('list-task-task-eta-unknown'));
    expect(screen.getByTestId('eta-primary').textContent).toBe('No ETA: task is failed');
    expect(screen.queryByTestId('eta-quota-reset')).toBeNull();
    expect(screen.queryByTestId('eta-resume-note')).toBeNull();

    fireEvent.click(screen.getByTestId('list-task-task-eta-quota'));
    expect(screen.getByTestId('eta-primary').textContent).toBe('No ETA while waiting for approval');
    expect(screen.queryByTestId('eta-quota-reset')).toBeNull();
    expect(screen.queryByTestId('eta-reset-task-eta-quota')).toBeNull();
    expect(screen.getByTestId('eta-resume-note').textContent).toContain(
      'computed anew after resume',
    );

    fireEvent.click(screen.getByTestId('list-task-task-eta-paused'));
    expect(screen.getByTestId('eta-primary').textContent).toBe('No ETA while paused');
    expect(screen.queryByTestId('eta-quota-reset')).toBeNull();
    expect(screen.getByTestId('eta-resume-note')).toBeTruthy();
  });
});

describe('knowledge management view in jsdom', () => {
  it('renders index status, layers, flags, preferences and exclusions read-only', () => {
    const { container } = render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('view-knowledge').getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(screen.getByTestId('view-knowledge'));
    expect(screen.getByTestId('view-knowledge').getAttribute('aria-pressed')).toBe('true');
    const view = screen.getByTestId('knowledge-view');
    expect(within(view).queryAllByRole('button')).toHaveLength(0);

    expect(within(view).getByTestId('knowledge-freshness').textContent).toContain('Stale');
    expect(within(view).getByTestId('knowledge-freshness').getAttribute('data-freshness')).toBe(
      'stale',
    );
    expect(within(view).getByTestId('knowledge-checked').textContent).toMatch(
      /^Checked at \d{2}:\d{2} UTC$/,
    );
    expect(within(view).getByTestId('knowledge-active-scope').textContent).toBe(
      'Active scope: main · default',
    );
    expect(within(view).getByTestId('knowledge-scope-1').textContent).toContain(
      'entries 14 · files 9 · symbols 5 · exclusions 4',
    );

    const layerOrder = [...container.querySelectorAll('[data-testid^="knowledge-layer-"]')].map(
      (node) => node.getAttribute('data-testid'),
    );
    expect(layerOrder).toEqual([
      'knowledge-layer-global_memory',
      'knowledge-layer-project_knowledge',
      'knowledge-layer-retained_task_state',
      'knowledge-layer-temporary_session_context',
      'knowledge-layer-agent_assignment_context',
      'knowledge-layer-retained_artifact',
    ]);
    expect(screen.getByTestId('knowledge-layer-agent_assignment_context').textContent).toContain(
      'No entries.',
    );

    const conflict = screen.getByTestId('knowledge-entry-flags-kn-cache-lifetime');
    expect(conflict.textContent).toContain('Conflict');
    expect(conflict.querySelector('.ph')).not.toBeNull();
    const stale = screen.getByTestId('knowledge-entry-flags-kn-deploy-procedure');
    expect(stale.textContent).toContain('Stale fact');
    expect(stale.textContent).toContain('Weak provenance');
    expect(screen.getByTestId('knowledge-entry-kn-global-misplaced').textContent).toContain(
      'Quarantined · not retrievable',
    );
    expect(screen.getByTestId('knowledge-entry-kn-env-secret').textContent).toContain(
      'Sensitivity: Sensitive',
    );
    expect(screen.getByTestId('knowledge-deletion-kn-build-convention').textContent).toBe(
      'Deletion requires explicit owner authorization',
    );
    expect(screen.getByTestId('knowledge-deletion-kn-env-secret').textContent).toBe(
      'Derived entry · deletion does not require explicit owner authorization',
    );

    const preferences = screen.getByTestId('knowledge-preferences');
    expect(preferences.textContent).toContain('Pending preference approvals (1)');
    expect(
      within(preferences).getByTestId('knowledge-preference-pref-cache-utc').textContent,
    ).toContain('Prefer tide readings in UTC in summaries.');
    const choices = [
      ...screen.getByTestId('knowledge-choices-pref-cache-utc').querySelectorAll('li'),
    ];
    expect(choices.map((choice) => choice.getAttribute('data-action'))).toEqual([
      'save_globally',
      'save_for_project',
      'ignore',
    ]);
    expect(choices.map((choice) => choice.textContent)).toEqual([
      'Save globally',
      'Save for this project',
      'Ignore (default)',
    ]);
    expect(choices[2]!.getAttribute('data-default')).toBe('true');
    expect(preferences.textContent).toContain('Reading a preference request never approves it.');
    expect(preferences.textContent).toContain(
      'Global promotion requires an explicit approval token.',
    );

    const exclusions = screen.getByTestId('knowledge-exclusions');
    expect(exclusions.textContent).toContain('Exclusions (4)');
    const exclusionRows = [...exclusions.querySelectorAll('li')].map((node) => node.textContent);
    expect(exclusionRows).toEqual([
      '.env · Reason: Sensitive',
      'dist/ · Reason: Generated',
      'node_modules/ · Reason: Dependency',
      'secrets/local.pem · Reason: Sensitive',
    ]);
    expect(screen.getByTestId('knowledge-readonly-note').textContent).toContain('Read-only');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('fails closed on a malformed read model and stays explicit when absent', () => {
    const broken = {
      ...fixture,
      knowledge: {
        ...(fixture.knowledge as unknown as Record<string, unknown>),
        schema_version: 2,
      },
    } as unknown as typeof fixture;
    render(<Shell fixture={broken} />);
    fireEvent.click(screen.getByTestId('view-knowledge'));
    expect(screen.getByTestId('knowledge-unavailable').getAttribute('data-knowledge-reason')).toBe(
      'interface_knowledge_payload',
    );
    expect(screen.queryByTestId('knowledge-index')).toBeNull();
    expect(screen.queryByTestId('knowledge-layers')).toBeNull();
    expect(screen.queryByTestId('knowledge-preferences')).toBeNull();
    cleanup();

    render(<Shell fixture={{ ...fixture, knowledge: null }} />);
    fireEvent.click(screen.getByTestId('view-knowledge'));
    expect(screen.getByTestId('knowledge-empty').textContent).toBe(
      'No knowledge read model in this fixture.',
    );
    expect(screen.queryByTestId('knowledge-layers')).toBeNull();
  });
});

describe('settings window in jsdom', () => {
  it('groups preferences in a modal that traps shortcuts and returns focus on Escape', () => {
    render(<Shell fixture={fixture} />);
    expect(screen.queryByTestId('family-ion')).toBeNull();
    expect(screen.queryByTestId('accent-input')).toBeNull();
    const trigger = screen.getByTestId('open-settings');
    fireEvent.click(trigger);
    const dialog = screen.getByRole('dialog', { name: 'Settings' });
    expect(document.activeElement).toBe(dialog);

    fireEvent.keyDown(window, { key: 'b', ctrlKey: true });
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    expect(screen.getByTestId('project-nav').hidden).toBe(false);
    expect(screen.queryByRole('dialog', { name: 'Command palette' })).toBeNull();

    openSettings('layout');
    expect(screen.getByTestId('panel-sizes').textContent).toContain('Inspector');
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByTestId('settings-dialog')).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it('opens from the command palette', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('open-palette'));
    const input = screen.getByLabelText('Filter commands');
    fireEvent.change(input, { target: { value: 'open settings' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(document.activeElement).toBe(screen.getByRole('dialog', { name: 'Settings' }));
  });
});

describe('signature layout template, visible elements and contextual surfacing in jsdom', () => {
  it('starts a fresh profile on the Signature template with every default element visible', () => {
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    expect(root.getAttribute('data-template')).toBe('signature');
    expect(defaultLayoutState().template).toBe('signature');
    expect(defaultLayoutState().visible).toEqual({
      projectList: true,
      inspector: true,
      activity: true,
    });
    openSettings('layout');
    expect(screen.getByTestId('layout-template').textContent).toContain('Signature');
    expect(screen.getByTestId('layout-template').textContent).toContain('profile-local');
    for (const element of ['projectList', 'inspector', 'activity']) {
      expect((screen.getByTestId(`layout-visible-${element}`) as HTMLInputElement).checked).toBe(
        true,
      );
    }
    expect(screen.getByTestId('layout-safety-note').textContent).toContain('pending approvals');
  });

  it('persists visible-element choices and restores Signature defaults', () => {
    render(<Shell fixture={fixture} />);
    const nav = screen.getByTestId('project-nav');
    const inspector = screen.getByTestId('inspector');
    expect(screen.getByRole('region', { name: 'Grouped activity' })).toBeTruthy();
    openSettings('layout');
    fireEvent.click(screen.getByTestId('layout-visible-projectList'));
    fireEvent.click(screen.getByTestId('layout-visible-inspector'));
    fireEvent.click(screen.getByTestId('layout-visible-activity'));
    expect(nav.hidden).toBe(true);
    expect(inspector.hidden).toBe(true);
    expect(screen.queryByRole('region', { name: 'Grouped activity' })).toBeNull();
    expect((screen.getByTestId('toggle-left') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('toggle-right') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId('toggle-left').getAttribute('aria-expanded')).toBe('false');
    const stored = JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}');
    expect(stored.template).toBe('signature');
    expect(stored.visible).toEqual({ projectList: false, inspector: false, activity: false });
    expect(stored.panels.leftCollapsed).toBe(false);
    expect(stored.scenarioId).toBeUndefined();
    expect(stored.pendingApproval).toBeUndefined();

    fireEvent.click(screen.getByTestId('settings-reset-layout'));
    expect(nav.hidden).toBe(false);
    expect(inspector.hidden).toBe(false);
    expect(screen.getByRole('region', { name: 'Grouped activity' })).toBeTruthy();
    expect((screen.getByTestId('toggle-left') as HTMLButtonElement).disabled).toBe(false);
    const restored = JSON.parse(localStorage.getItem('impkeeper.shell.layout.v1') ?? '{}');
    expect(restored.template).toBe('signature');
    expect(restored.visible).toEqual({ projectList: true, inspector: true, activity: true });
    expect(screen.getByTestId('shell-root').getAttribute('data-template')).toBe('signature');
  });

  it('keeps project identity, run state, pending approvals and emergency-stop availability when every optional element is hidden', () => {
    const stored = {
      ...defaultLayoutState(),
      visible: { projectList: false, inspector: false, activity: false },
    };
    localStorage.setItem('impkeeper.shell.layout.v1', JSON.stringify(stored));
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    expect(root.getAttribute('data-template')).toBe('signature');
    fireEvent.click(screen.getByTestId('scenario-coding'));
    expect(screen.getByTestId('project-nav').hidden).toBe(true);
    expect(screen.getByTestId('inspector').hidden).toBe(true);
    expect(screen.getByTestId('safety-bar').textContent).toContain('Tidepool');
    expect(screen.getByTestId('safety-run-state').textContent).toContain('Waiting for approval');
    expect(screen.getByTestId('safety-approvals').getAttribute('data-pending')).toBe('true');
    expect(screen.getByTestId('safety-approvals').textContent).toContain('Pending approval');
    expect(screen.getByTestId('safety-emergency').textContent).toContain('Emergency stop');
    expect(screen.getByTestId('safety-emergency').textContent).toContain('live view only');
    expect(
      screen.queryAllByRole('button', { name: /^(approve|deny|pause|stop|cancel|steer)/i }),
    ).toHaveLength(0);
    expect(screen.getByTestId('simulation-tag').textContent).toContain('Local simulation');
    fireEvent.keyDown(window, { key: 'b', ctrlKey: true });
    fireEvent.keyDown(window, { key: 'i', ctrlKey: true });
    expect(screen.getByTestId('project-nav').hidden).toBe(true);
    expect(screen.getByTestId('inspector').hidden).toBe(true);
    expect(screen.getByTestId('safety-bar').textContent).toContain('Pending approval');
    const simBefore = root.getAttribute('data-scenario-sim');
    expect(simBefore).toBeTruthy();
    openSettings('layout');
    for (const element of ['projectList', 'inspector', 'activity']) {
      fireEvent.click(screen.getByTestId(`layout-visible-${element}`));
    }
    for (const element of ['projectList', 'inspector', 'activity']) {
      fireEvent.click(screen.getByTestId(`layout-visible-${element}`));
    }
    expect(root.getAttribute('data-scenario-sim')).toBe(simBefore);
    expect(screen.getByTestId('safety-bar').textContent).toContain('Pending approval');
  });

  it('falls back to Signature defaults on an unknown template or an invalid visible preference', () => {
    for (const invalid of [
      { ...defaultLayoutState(), template: 'minimal' },
      {
        ...defaultLayoutState(),
        visible: { projectList: false, inspector: false, activity: false, sidebar: true },
      },
      { ...defaultLayoutState(), visible: null },
      { ...defaultLayoutState(), visible: { projectList: false } },
    ]) {
      localStorage.setItem('impkeeper.shell.layout.v1', JSON.stringify(invalid));
      const { unmount } = render(<Shell fixture={fixture} />);
      expect(screen.getByTestId('layout-error').textContent).toContain('interface_layout_state');
      expect(screen.getByTestId('shell-root').getAttribute('data-template')).toBe('signature');
      expect(screen.getByTestId('project-nav').hidden).toBe(false);
      expect(screen.getByTestId('inspector').hidden).toBe(false);
      expect(screen.getByTestId('safety-bar')).toBeTruthy();
      unmount();
      localStorage.clear();
    }
  });

  it('surfaces changed files only while the inspector is hidden and keeps it for the hysteresis delay', () => {
    vi.useFakeTimers();
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('scenario-coding'));
    expect(screen.queryByTestId('surfaced-changedFiles')).toBeNull();
    expect(screen.getByTestId('surfacing-announcement').textContent).toBe('');

    openSettings('layout');
    fireEvent.click(screen.getByTestId('layout-visible-inspector'));
    closeSettings();
    expect(screen.getByTestId('inspector').hidden).toBe(true);
    const chip = screen.getByTestId('surfaced-changedFiles');
    expect(chip.textContent).toContain('Changed files');
    expect(chip.textContent).toContain('2 changed');
    const zone = screen.getByTestId('surfacing-zone');
    expect(zone.querySelectorAll('button, a, input, select, textarea, [tabindex]')).toHaveLength(0);
    const announcement = screen.getByTestId('surfacing-announcement');
    expect(announcement.getAttribute('aria-live')).toBe('polite');
    expect(announcement.textContent).toBe('Surfaced: Changed files: 2 changed');
    expect(screen.getByTestId('inspector').hidden).toBe(true);

    // Re-showing the inspector clears the chip and its announcement at once
    // instead of holding a duplicate for the hysteresis delay.
    openSettings('layout');
    fireEvent.click(screen.getByTestId('layout-visible-inspector'));
    closeSettings();
    expect(screen.getByTestId('inspector').hidden).toBe(false);
    expect(screen.queryByTestId('surfaced-changedFiles')).toBeNull();
    expect(screen.getByTestId('surfacing-announcement').textContent).toBe('');
    openSettings('layout');
    fireEvent.click(screen.getByTestId('layout-visible-inspector'));
    closeSettings();
    expect(screen.getByTestId('inspector').hidden).toBe(true);
    expect(screen.getByTestId('surfaced-changedFiles')).toBeTruthy();

    fireEvent.click(screen.getByTestId('scenario-question'));
    expect(screen.getByTestId('surfaced-changedFiles')).toBeTruthy();
    act(() => {
      vi.advanceTimersByTime(SURFACING_HYSTERESIS_MS - 1);
    });
    expect(screen.getByTestId('surfaced-changedFiles')).toBeTruthy();
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(screen.queryByTestId('surfaced-changedFiles')).toBeNull();
    expect(screen.getByTestId('surfacing-announcement').textContent).toBe('');
    expect(container.querySelector('.sb-surfacing-zone')).toBeNull();
  });
});

describe('vault management view in jsdom', () => {
  it('renders the vault lock state and credential metadata read-only', () => {
    const { container } = render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('view-vault').getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(screen.getByTestId('view-vault'));
    expect(screen.getByTestId('view-vault').getAttribute('aria-pressed')).toBe('true');
    const view = screen.getByTestId('vault-view');
    expect(within(view).queryAllByRole('button')).toHaveLength(0);

    const stateLabel = within(view).getByTestId('vault-state-label');
    expect(stateLabel.textContent).toContain('Locked');
    expect(stateLabel.getAttribute('data-vault-state')).toBe('locked');
    expect(stateLabel.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
    expect(within(view).getByTestId('vault-checked').textContent).toMatch(
      /^Checked at \d{2}:\d{2} UTC$/,
    );
    expect(within(view).getByTestId('vault-unlock-mode').textContent).toBe('Unlock mode: Manual');
    expect(within(view).getByTestId('vault-format').textContent).toBe(
      'Format version: 1 · Key epoch: 1',
    );

    expect(within(view).getByTestId('vault-credentials').textContent).toContain(
      'Credential metadata (4)',
    );
    const rowIds = [...container.querySelectorAll('[data-testid^="vault-credential-cred-"]')].map(
      (node) => node.getAttribute('data-testid'),
    );
    expect(rowIds).toEqual([
      'vault-credential-cred-anthropic-console',
      'vault-credential-cred-deepseek-api',
      'vault-credential-cred-openai-oauth',
      'vault-credential-cred-openai-work',
    ]);

    const expiredRow = screen.getByTestId('vault-credential-cred-anthropic-console');
    expect(expiredRow.textContent).toContain(
      'Provider: anthropic · Route: anthropic-console · Kind: API key',
    );
    expect(expiredRow.textContent).toContain('Vault slot: project-tidepool/anthropic-console');
    expect(expiredRow.textContent).toContain('Expired');
    expect(expiredRow.textContent).toContain('Policy: Allowed · Consent not required');
    expect(expiredRow.querySelector('.sb-vault-pill .ph')?.getAttribute('aria-hidden')).toBe(
      'true',
    );
    expect(screen.getByTestId('vault-expiry-cred-anthropic-console').textContent).toMatch(
      /^Expires at \d{2}:\d{2} UTC$/,
    );

    const presentRow = screen.getByTestId('vault-credential-cred-openai-oauth');
    expect(presentRow.textContent).toContain(
      'Provider: openai · Route: openai-codex · Kind: OAuth token',
    );
    expect(presentRow.textContent).toContain('Present');
    expect(presentRow.textContent).toContain('Policy: Approval required · Consent granted');
    expect(screen.getByTestId('vault-expiry-cred-openai-oauth').textContent).toMatch(
      /^Expires at \d{2}:\d{2} UTC$/,
    );

    const missingRow = screen.getByTestId('vault-credential-cred-openai-work');
    expect(missingRow.textContent).toContain(
      'Provider: openai · Route: openai-work · Kind: Provider key',
    );
    expect(missingRow.textContent).toContain('Missing');
    expect(missingRow.textContent).toContain('Policy: Denied · Consent pending');
    expect(screen.getByTestId('vault-expiry-cred-openai-work').textContent).toBe(
      'No recorded expiry',
    );
    expect(screen.getByTestId('vault-expiry-cred-deepseek-api').textContent).toBe(
      'No recorded expiry',
    );

    const readonlyNote = screen.getByTestId('vault-readonly-note').textContent;
    expect(readonlyNote).toContain('Read-only vault view');
    expect(readonlyNote).toContain('no unlock, lock, rotate, revoke, delete or edit control');
    expect(readonlyNote).toContain('carried forward');
    expect(readonlyNote).toContain('Local simulation');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('renders the explicit uninitialized note and the empty credential metadata state', () => {
    const uninitialized = structuredClone(fixture);
    uninitialized.vault = {
      schema_version: 1,
      project_id: 'project-tidepool',
      vault: {
        state: 'uninitialized',
        unlock_mode: null,
        format_version: null,
        key_epoch: 0,
        checked_at: 1_768_000_660,
      },
      credentials: [],
    };
    expect(validateShellFixture(uninitialized).ok).toBe(true);
    render(<Shell fixture={uninitialized} />);
    fireEvent.click(screen.getByTestId('view-vault'));
    const view = screen.getByTestId('vault-view');
    const stateLabel = within(view).getByTestId('vault-state-label');
    expect(stateLabel.getAttribute('data-vault-state')).toBe('uninitialized');
    expect(stateLabel.textContent).toContain('Uninitialized');
    expect(within(view).getByTestId('vault-uninitialized-note').textContent).toBe(
      'Vault is not initialized. No credential metadata is recorded.',
    );
    expect(within(view).queryByTestId('vault-unlock-mode')).toBeNull();
    expect(within(view).queryByTestId('vault-format')).toBeNull();
    expect(within(view).getByTestId('vault-credentials-empty').textContent).toBe(
      'No credential metadata recorded.',
    );
    expect(within(view).queryByTestId('vault-credential-list')).toBeNull();
    cleanup();

    const emptyCredentials = structuredClone(fixture);
    emptyCredentials.vault = {
      schema_version: 1,
      project_id: 'project-tidepool',
      vault: {
        state: 'locked',
        unlock_mode: 'manual',
        format_version: 1,
        key_epoch: 2,
        checked_at: 8_640_000_000_000,
      },
      credentials: [],
    };
    expect(validateShellFixture(emptyCredentials).ok).toBe(true);
    render(<Shell fixture={emptyCredentials} />);
    fireEvent.click(screen.getByTestId('view-vault'));
    const emptyView = screen.getByTestId('vault-view');
    expect(within(emptyView).getByTestId('vault-credentials-empty').textContent).toBe(
      'No credential metadata recorded.',
    );
    expect(within(emptyView).queryByTestId('vault-uninitialized-note')).toBeNull();
    expect(within(emptyView).getByTestId('vault-unlock-mode').textContent).toBe(
      'Unlock mode: Manual',
    );
    expect(within(emptyView).getByTestId('vault-format').textContent).toBe(
      'Format version: 1 · Key epoch: 2',
    );
    expect(within(emptyView).getByTestId('vault-checked').textContent).toBe('Checked at 00:00 UTC');
    expect(within(emptyView).getByTestId('vault-credentials').textContent).toContain(
      'Credential metadata (0)',
    );
  });

  it('fails closed on a secret-bearing payload without echoing the canary and renders the absent state', () => {
    const canary = 'canary-vault-secret-value-must-not-render';
    const malicious = {
      ...fixture,
      vault: {
        ...(fixture.vault as unknown as Record<string, unknown>),
        credentials: (fixture.vault?.credentials ?? []).map(
          (row: Record<string, unknown>, index: number) =>
            index === 0 ? { ...row, secret_value: canary } : row,
        ),
      },
    } as unknown as typeof fixture;
    const validation = validateShellFixture(malicious);
    expect(validation).toEqual({ ok: false, label: 'interface_fixture_vault' });
    expect(JSON.stringify(validation)).not.toContain(canary);

    const { container } = render(<Shell fixture={malicious} />);
    fireEvent.click(screen.getByTestId('view-vault'));
    expect(screen.getByTestId('vault-unavailable').getAttribute('data-vault-reason')).toBe(
      'interface_vault_payload',
    );
    expect(screen.queryByTestId('vault-state')).toBeNull();
    expect(screen.queryByTestId('vault-credentials')).toBeNull();
    expect(container.innerHTML).not.toContain(canary);
    expect(container.textContent).not.toContain(canary);
    expect(document.documentElement.outerHTML).not.toContain(canary);
    cleanup();

    const brokenSchema = {
      ...fixture,
      vault: { ...(fixture.vault as unknown as Record<string, unknown>), schema_version: 2 },
    } as unknown as typeof fixture;
    render(<Shell fixture={brokenSchema} />);
    fireEvent.click(screen.getByTestId('view-vault'));
    expect(screen.getByTestId('vault-unavailable').getAttribute('data-vault-reason')).toBe(
      'interface_vault_payload',
    );
    expect(screen.queryByTestId('vault-state')).toBeNull();
    cleanup();

    render(<Shell fixture={{ ...fixture, vault: null }} />);
    fireEvent.click(screen.getByTestId('view-vault'));
    expect(screen.getByTestId('vault-empty').textContent).toBe(
      'No vault read model in this fixture.',
    );
    expect(screen.queryByTestId('vault-credentials')).toBeNull();
  });
});

describe('extension management view in jsdom', () => {
  it('renders installed extension metadata, activation, permissions, provenance and advisories read-only', () => {
    const { container } = render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('view-extensions').getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(screen.getByTestId('view-extensions'));
    expect(screen.getByTestId('view-extensions').getAttribute('aria-pressed')).toBe('true');
    const view = screen.getByTestId('extension-view');
    expect(within(view).queryAllByRole('button')).toHaveLength(0);

    const rowIds = [...container.querySelectorAll('[data-testid^="extension-row-"]')].map((node) =>
      node.getAttribute('data-testid'),
    );
    expect(rowIds).toEqual([
      'extension-row-plugin-cache-warmer-0.3.0',
      'extension-row-skill-diff-reviewer-1.2.0',
      'extension-row-tool-lint-fix-0.9.3',
    ]);

    const skillRow = screen.getByTestId('extension-row-skill-diff-reviewer-1.2.0');
    expect(skillRow.textContent).toContain('Diff Reviewer');
    expect(skillRow.textContent).toContain('Id: skill-diff-reviewer');
    expect(skillRow.textContent).toContain('Version: 1.2.0');
    expect(skillRow.textContent).toContain('Type: Skill');
    expect(skillRow.textContent).toContain('Origin: Local directory · Install scope: Project');
    expect(skillRow.textContent).toContain('Reviews recorded diffs against project conventions.');
    const installPill = screen.getByTestId('extension-install-state-skill-diff-reviewer-1.2.0');
    expect(installPill.textContent).toBe('Installed (disabled)');
    expect(installPill.getAttribute('data-install-state')).toBe('installed_disabled');
    expect(installPill.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');

    const activation = screen.getByTestId('extension-activation-skill-diff-reviewer-1.2.0');
    expect(activation.getAttribute('data-activation-summary')).toBe('active');
    expect(activation.textContent).toContain('Activation: Active');
    expect(activation.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
    const scope = screen.getByTestId(
      'extension-scope-skill-diff-reviewer-1.2.0-project-project-tidepool',
    );
    expect(scope.textContent).toContain('Project · project-tidepool');
    expect(scope.querySelector('.sb-ext-pill')?.getAttribute('data-state')).toBe('active');
    expect(scope.querySelector('.sb-ext-pill .ph')?.getAttribute('aria-hidden')).toBe('true');

    const review = screen.getByTestId('extension-review-skill-diff-reviewer-1.2.0');
    expect(review.textContent).toContain('Reviewed');
    expect(review.querySelector('.sb-ext-pill .ph')?.getAttribute('aria-hidden')).toBe('true');
    expect(
      screen.getByTestId('extension-permission-summary-skill-diff-reviewer-1.2.0').textContent,
    ).toBe('Permissions (2): File read × 1, Network × 1');
    const permissions = screen.getByTestId('extension-permissions-skill-diff-reviewer-1.2.0');
    expect(permissions.textContent).toContain('File read: src/**');
    expect(permissions.textContent).toContain('Network: registry.local');

    const skillProvenance = screen.getByTestId('extension-provenance-skill-diff-reviewer-1.2.0');
    expect(skillProvenance.textContent).toContain('Trust class:');
    expect(skillProvenance.textContent).toContain('Verified');
    expect(skillProvenance.textContent).toContain(
      'Source: Registry · Publisher: tidepool-publisher',
    );
    expect(skillProvenance.textContent).toContain('Signers: tidepool-signer');
    expect(skillProvenance.textContent).toContain(
      'License: Apache-2.0 · Integrity digest: Recorded · Local edited: No',
    );
    const skillEffective = screen.getByTestId(
      'extension-effective-trust-skill-diff-reviewer-1.2.0',
    );
    expect(skillEffective.getAttribute('data-effective-trust')).toBe('verified');
    expect(skillEffective.getAttribute('data-trust-forced')).toBe('false');

    const skillCompatibility = screen.getByTestId(
      'extension-compatibility-skill-diff-reviewer-1.2.0',
    );
    expect(skillCompatibility.textContent).toContain('Fully compatible');
    expect(skillCompatibility.textContent).toContain('Adapted');
    expect(skillCompatibility.querySelectorAll('.ph[aria-hidden="true"]').length).toBe(2);
    expect(
      screen.getByTestId('extension-advisory-match-skill-diff-reviewer-1.2.0-advisory-001')
        .textContent,
    ).toContain('Advisory');
    expect(
      screen.getByTestId('extension-advisory-match-skill-diff-reviewer-1.2.0-advisory-001')
        .textContent,
    ).toContain('Medium');

    const quarantinedRow = screen.getByTestId('extension-row-plugin-cache-warmer-0.3.0');
    expect(quarantinedRow.textContent).toContain('Type: Plugin');
    expect(quarantinedRow.textContent).toContain('Origin: Archive');
    const quarantinedActivation = screen.getByTestId(
      'extension-activation-plugin-cache-warmer-0.3.0',
    );
    expect(quarantinedActivation.getAttribute('data-activation-summary')).toBe('revoked');
    expect(quarantinedActivation.textContent).toContain('Activation: Revoked');
    const quarantinedEffective = screen.getByTestId(
      'extension-effective-trust-plugin-cache-warmer-0.3.0',
    );
    expect(quarantinedEffective.getAttribute('data-effective-trust')).toBe('quarantined');
    expect(quarantinedEffective.getAttribute('data-trust-forced')).toBe('true');
    expect(quarantinedEffective.textContent).toContain('Quarantined');
    expect(quarantinedEffective.textContent).toContain('forced by revocation');
    expect(
      screen.getByTestId('extension-advisory-match-plugin-cache-warmer-0.3.0-revocation-001')
        .textContent,
    ).toContain('Revocation');
    expect(
      screen.getByTestId('extension-advisory-match-plugin-cache-warmer-0.3.0-revocation-001')
        .textContent,
    ).toContain('Critical');

    const modifiedRow = screen.getByTestId('extension-row-tool-lint-fix-0.9.3');
    expect(modifiedRow.textContent).toContain('Type: Tool');
    expect(modifiedRow.textContent).toContain('Permission review:');
    expect(screen.getByTestId('extension-review-tool-lint-fix-0.9.3').textContent).toContain(
      'Unreviewed',
    );
    expect(screen.getByTestId('extension-permission-summary-tool-lint-fix-0.9.3').textContent).toBe(
      'Permissions (1): File write × 1',
    );
    expect(screen.getByTestId('extension-provenance-tool-lint-fix-0.9.3').textContent).toContain(
      'Modified',
    );
    expect(screen.getByTestId('extension-provenance-tool-lint-fix-0.9.3').textContent).toContain(
      'License: MIT · Integrity digest: Not recorded · Local edited: Yes',
    );
    expect(screen.getByTestId('extension-compatibility-tool-lint-fix-0.9.3').textContent).toContain(
      'Requires configuration',
    );
    expect(screen.getByTestId('extension-advisories-empty-tool-lint-fix-0.9.3').textContent).toBe(
      'No matching advisories.',
    );

    expect(screen.getByTestId('extension-advisory-section').textContent).toContain(
      'Advisories and revocations (2)',
    );
    expect(screen.getByTestId('extension-advisory-advisory-001').textContent).toContain(
      'skill-diff-reviewer@1.2.0',
    );
    expect(screen.getByTestId('extension-advisory-advisory-001').textContent).toContain(
      'Reason: deprecated-api · Issuer: tidepool-registry',
    );
    expect(screen.getByTestId('extension-advisory-revocation-001').textContent).toContain(
      'plugin-cache-warmer@0.3.0',
    );
    expect(screen.getByTestId('extension-advisory-revocation-001').textContent).toContain(
      'Reason: malicious-behavior · Issuer: tidepool-security',
    );

    const readonlyNote = screen.getByTestId('extension-readonly-note').textContent;
    expect(readonlyNote).toContain('Read-only extension view');
    expect(readonlyNote).toContain(
      'no install, activate, deactivate, revoke, edit, delete or load control',
    );
    expect(readonlyNote).toContain('carried forward');
    expect(readonlyNote).toContain('Local simulation');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('renders the explicit empty states and a forced quarantine without provenance', () => {
    const emptyProject = structuredClone(fixture);
    emptyProject.extensions = {
      schema_version: 1,
      project_id: 'project-tidepool',
      extensions: [],
      advisories: [],
    };
    expect(validateShellFixture(emptyProject).ok).toBe(true);
    render(<Shell fixture={emptyProject} />);
    fireEvent.click(screen.getByTestId('view-extensions'));
    expect(screen.getByTestId('extensions-empty').textContent).toBe(
      'No extensions installed in this project.',
    );
    expect(screen.getByTestId('extension-advisories-empty').textContent).toBe(
      'No recorded advisories.',
    );
    expect(screen.queryByTestId('extension-list')).toBeNull();
    cleanup();

    const sparse = structuredClone(fixture);
    sparse.extensions = {
      schema_version: 1,
      project_id: 'project-tidepool',
      extensions: [
        {
          extension_id: 'theme-contrast',
          version: '2.0.0',
          extension_type: 'theme',
          name: 'Contrast Theme',
          description: 'Recorded contrast theme metadata.',
          origin_kind: 'manual',
          install_state: 'installed_disabled',
          install_scope: 'global',
          activations: [],
          permission_review: 'unreviewed',
          permissions: [],
          provenance: null,
          compatibility_labels: [],
        },
      ],
      advisories: [],
    };
    expect(validateShellFixture(sparse).ok).toBe(true);
    render(<Shell fixture={sparse} />);
    fireEvent.click(screen.getByTestId('view-extensions'));
    const sparseView = screen.getByTestId('extension-view');
    expect(
      within(sparseView).getByTestId('extension-activations-empty-theme-contrast-2.0.0')
        .textContent,
    ).toBe('No recorded activation scopes.');
    expect(
      within(sparseView)
        .getByTestId('extension-activation-theme-contrast-2.0.0')
        .getAttribute('data-activation-summary'),
    ).toBe('none');
    expect(
      within(sparseView).getByTestId('extension-permission-summary-theme-contrast-2.0.0')
        .textContent,
    ).toBe('No permission requests recorded.');
    expect(
      within(sparseView).getByTestId('extension-provenance-empty-theme-contrast-2.0.0').textContent,
    ).toBe('No recorded provenance.');
    expect(
      within(sparseView).getByTestId('extension-compatibility-empty-theme-contrast-2.0.0')
        .textContent,
    ).toBe('No recorded compatibility labels.');
    expect(
      within(sparseView).getByTestId('extension-advisories-empty-theme-contrast-2.0.0').textContent,
    ).toBe('No matching advisories.');
    expect(within(sparseView).getByTestId('extension-advisories-empty').textContent).toBe(
      'No recorded advisories.',
    );
    expect(
      within(sparseView).queryByTestId('extension-effective-trust-theme-contrast-2.0.0'),
    ).toBeNull();
    cleanup();

    const forced = structuredClone(sparse);
    forced.extensions = {
      ...sparse.extensions!,
      advisories: [
        {
          advisory_id: 'revocation-002',
          extension_id: 'theme-contrast',
          version: '2.0.0',
          kind: 'revocation',
          severity: 'high',
          reason: 'test-reason',
          issuer: 'test-issuer',
        },
      ],
    };
    expect(validateShellFixture(forced).ok).toBe(true);
    render(<Shell fixture={forced} />);
    fireEvent.click(screen.getByTestId('view-extensions'));
    expect(screen.getByTestId('extension-provenance-empty-theme-contrast-2.0.0').textContent).toBe(
      'No recorded provenance.',
    );
    const forcedEffective = screen.getByTestId('extension-effective-trust-theme-contrast-2.0.0');
    expect(forcedEffective.getAttribute('data-effective-trust')).toBe('quarantined');
    expect(forcedEffective.getAttribute('data-trust-forced')).toBe('true');
    expect(forcedEffective.textContent).toContain('forced by revocation');
  });

  it('fails closed on a canary-bearing payload without echoing the canary and renders the absent state', () => {
    const canary = 'canary-extension-body-must-not-render';
    const malicious = {
      ...fixture,
      extensions: {
        ...(fixture.extensions as unknown as Record<string, unknown>),
        extensions: (fixture.extensions?.extensions ?? []).map((row, index) =>
          index === 0 ? { ...row, instruction_body: canary } : row,
        ),
      },
    } as unknown as typeof fixture;
    const validation = validateShellFixture(malicious);
    expect(validation).toEqual({ ok: false, label: 'interface_fixture_extension' });
    expect(JSON.stringify(validation)).not.toContain(canary);

    const { container } = render(<Shell fixture={malicious} />);
    fireEvent.click(screen.getByTestId('view-extensions'));
    expect(screen.getByTestId('extension-unavailable').getAttribute('data-extension-reason')).toBe(
      'interface_extension_payload',
    );
    expect(screen.queryByTestId('extension-list-section')).toBeNull();
    expect(screen.queryByTestId('extension-provenance')).toBeNull();
    expect(screen.queryByTestId('extension-advisory-section')).toBeNull();
    expect(container.innerHTML).not.toContain(canary);
    expect(container.textContent).not.toContain(canary);
    expect(document.documentElement.outerHTML).not.toContain(canary);
    cleanup();

    const brokenSchema = {
      ...fixture,
      extensions: {
        ...(fixture.extensions as unknown as Record<string, unknown>),
        schema_version: 2,
      },
    } as unknown as typeof fixture;
    render(<Shell fixture={brokenSchema} />);
    fireEvent.click(screen.getByTestId('view-extensions'));
    expect(screen.getByTestId('extension-unavailable').getAttribute('data-extension-reason')).toBe(
      'interface_extension_payload',
    );
    expect(screen.queryByTestId('extension-list-section')).toBeNull();
    cleanup();

    render(<Shell fixture={{ ...fixture, extensions: null }} />);
    fireEvent.click(screen.getByTestId('view-extensions'));
    expect(screen.getByTestId('extension-empty').textContent).toBe(
      'No extension read model in this fixture.',
    );
    expect(screen.queryByTestId('extension-list-section')).toBeNull();
  });
});

describe('security dashboard management view in jsdom', () => {
  it('renders categories and recent audit entries read-only without secrets', () => {
    const { container } = render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('view-security').getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(screen.getByTestId('view-security'));
    expect(screen.getByTestId('view-security').getAttribute('aria-pressed')).toBe('true');
    const view = screen.getByTestId('security-view');
    expect(within(view).queryAllByRole('button')).toHaveLength(0);
    expect(screen.getByTestId('security-captured').textContent).toMatch(
      /^Captured at \d\d:\d\d UTC$/,
    );
    expect(screen.getByTestId('security-entry-count').textContent).toBe('Recorded entries: 14');
    const truncated = screen.getByTestId('security-truncated-state');
    expect(truncated.getAttribute('data-truncated')).toBe('false');
    expect(truncated.textContent).toBe('Not truncated: all recorded entries are included.');
    expect(truncated.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
    expect(screen.getByTestId('security-redaction-note').textContent).toBe(
      'Audit detail payloads are not included in this read model.',
    );

    const categoryIds = [...container.querySelectorAll('.sb-sec-category')].map((node) =>
      node.getAttribute('data-testid'),
    );
    expect(categoryIds).toEqual([
      'security-category-grants',
      'security-category-approvals',
      'security-category-credential_use',
      'security-category-targets',
      'security-category-authentication',
      'security-category-blocked_actions',
      'security-category-sandbox_violations',
      'security-category-browser_remote_sessions',
      'security-category-plugins_extensions',
      'security-category-transfers',
      'security-category-policy_changes',
    ]);
    const categoryList = screen.getByTestId('security-category-list');
    expect(categoryList.textContent).toContain('Grants (2)');
    expect(categoryList.textContent).toContain('Approvals (2)');
    expect(categoryList.textContent).toContain('Credential use (2)');
    expect(categoryList.textContent).toContain('Targets (1)');
    expect(categoryList.textContent).toContain('Authentication (2)');
    expect(categoryList.textContent).toContain('Blocked actions (1)');
    expect(categoryList.textContent).toContain('Sandbox violations (1)');
    expect(categoryList.textContent).toContain('Browser and remote sessions (2)');
    expect(categoryList.textContent).toContain('Plugins and extensions (0)');
    expect(categoryList.textContent).toContain('Transfers (0)');
    expect(categoryList.textContent).toContain('Policy changes (1)');

    const grantsEntries = [
      ...container.querySelectorAll(
        '[data-testid="security-category-entries-grants"] [data-testid^="security-entry-"]',
      ),
    ].map((node) => node.getAttribute('data-testid'));
    expect(grantsEntries).toEqual(['security-entry-4', 'security-entry-3']);
    const grantRow = screen.getByTestId('security-entry-4');
    expect(grantRow.textContent).toContain('#4 · Grant revoked');
    expect(grantRow.textContent).toContain('Revoked');
    expect(grantRow.textContent).toContain('Actor: owner · Target: grant-provider-tidepool');
    expect(grantRow.textContent).toMatch(/Recorded \d\d:\d\d UTC/);
    expect(grantRow.querySelector('.sb-sec-pill')?.getAttribute('data-outcome')).toBe('revoked');
    expect(grantRow.querySelector('.sb-sec-pill .ph')?.getAttribute('aria-hidden')).toBe('true');
    expect(screen.getByTestId('security-category-empty-plugins_extensions').textContent).toBe(
      'No recorded entries in this category.',
    );
    expect(screen.getByTestId('security-category-empty-transfers').textContent).toBe(
      'No recorded entries in this category.',
    );

    const readonlyNote = screen.getByTestId('security-readonly-note').textContent;
    expect(readonlyNote).toContain('Read-only security view');
    expect(readonlyNote).toContain('no revoke, unlock, lock, export, edit or delete control');
    expect(readonlyNote).toContain('carried forward');
    expect(readonlyNote).toContain('Local simulation');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('renders explicit empty, truncated and per-category bounded states', () => {
    const emptyProject = structuredClone(fixture);
    emptyProject.security = {
      schema_version: 1,
      project_id: 'project-tidepool',
      captured_at: 1_768_000_900,
      truncated: false,
      entries: [],
    };
    expect(validateShellFixture(emptyProject).ok).toBe(true);
    render(<Shell fixture={emptyProject} />);
    fireEvent.click(screen.getByTestId('view-security'));
    expect(screen.getByTestId('security-empty').textContent).toBe(
      'No recorded security audit entries.',
    );
    expect(screen.getByTestId('security-category-empty-grants').textContent).toBe(
      'No recorded entries in this category.',
    );
    expect(screen.getByTestId('security-entry-count').textContent).toBe('Recorded entries: 0');
    cleanup();

    const truncatedProject = structuredClone(fixture);
    truncatedProject.security = {
      schema_version: 1,
      project_id: 'project-tidepool',
      captured_at: 1_768_002_000,
      truncated: true,
      entries: Array.from({ length: 128 }, (_, index) => ({
        seq: index + 1,
        action: 'grant_created' as const,
        outcome: 'created' as const,
        actor: 'runtime',
        target: `grant-${index + 1}`,
        created_at: 1_768_000_000 + index,
      })),
    };
    expect(validateShellFixture(truncatedProject).ok).toBe(true);
    const { container } = render(<Shell fixture={truncatedProject} />);
    fireEvent.click(screen.getByTestId('view-security'));
    expect(screen.getByTestId('security-entry-count').textContent).toBe('Recorded entries: 128');
    const truncatedState = screen.getByTestId('security-truncated-state');
    expect(truncatedState.getAttribute('data-truncated')).toBe('true');
    expect(truncatedState.textContent).toBe(
      'Truncated: showing the most recent 128 entries; older entries are not included.',
    );
    expect(screen.getByTestId('security-category-truncated-grants').textContent).toBe(
      'Showing the 8 most recent of 128 entries.',
    );
    const recentSeqs = [
      ...container.querySelectorAll(
        '[data-testid="security-category-entries-grants"] [data-testid^="security-entry-"]',
      ),
    ].map((node) => node.getAttribute('data-testid'));
    expect(recentSeqs).toEqual([
      'security-entry-128',
      'security-entry-127',
      'security-entry-126',
      'security-entry-125',
      'security-entry-124',
      'security-entry-123',
      'security-entry-122',
      'security-entry-121',
    ]);
    expect(screen.queryByTestId('security-empty')).toBeNull();
  });

  it('fails closed on a canary-bearing payload without echoing it and renders the absent state', () => {
    const canary = 'canary-security-detail-must-not-render';
    const malicious = {
      ...fixture,
      security: {
        ...(fixture.security as unknown as Record<string, unknown>),
        entries: (fixture.security?.entries ?? []).map((row, index) =>
          index === 0 ? { ...row, detail: canary, secret_value: canary } : row,
        ),
      },
    } as unknown as typeof fixture;
    const validation = validateShellFixture(malicious);
    expect(validation).toEqual({ ok: false, label: 'interface_fixture_security' });
    expect(JSON.stringify(validation)).not.toContain(canary);

    const { container } = render(<Shell fixture={malicious} />);
    fireEvent.click(screen.getByTestId('view-security'));
    const unavailable = screen.getByTestId('security-unavailable');
    expect(unavailable).not.toBeNull();
    expect(unavailable.getAttribute('data-security-reason')).toBe('interface_security_payload');
    expect(screen.getByTestId('security-view')).not.toBeNull();
    expect(screen.queryByTestId('security-category-list')).toBeNull();
    expect(screen.queryByTestId('security-summary')).toBeNull();
    expect(container.innerHTML).not.toContain(canary);
    expect(container.textContent).not.toContain(canary);
    expect(document.documentElement.outerHTML).not.toContain(canary);
    cleanup();

    const brokenSchema = {
      ...fixture,
      security: {
        ...(fixture.security as unknown as Record<string, unknown>),
        schema_version: 2,
      },
    } as unknown as typeof fixture;
    render(<Shell fixture={brokenSchema} />);
    fireEvent.click(screen.getByTestId('view-security'));
    expect(screen.getByTestId('security-unavailable').getAttribute('data-security-reason')).toBe(
      'interface_security_payload',
    );
    expect(screen.queryByTestId('security-categories')).toBeNull();
    cleanup();

    render(<Shell fixture={{ ...fixture, security: null }} />);
    fireEvent.click(screen.getByTestId('view-security'));
    expect(screen.getByTestId('security-absent').textContent).toBe(
      'No security read model in this fixture.',
    );
    expect(screen.queryByTestId('security-categories')).toBeNull();
  });
});

describe('analytics dashboard management view in jsdom', () => {
  it('renders categories, metric and breakdown rows read-only without unknown as zero', () => {
    const { container } = render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('view-analytics').getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(screen.getByTestId('view-analytics'));
    expect(screen.getByTestId('view-analytics').getAttribute('aria-pressed')).toBe('true');
    const view = screen.getByTestId('analytics-view');
    expect(within(view).queryAllByRole('button')).toHaveLength(0);
    expect(screen.getByTestId('analytics-captured').textContent).toMatch(
      /^Captured at \d\d:\d\d UTC$/,
    );
    expect(screen.getByTestId('analytics-window').textContent).toBe(
      'Window: 2026-01-09 22:06–2026-01-10 00:06 UTC',
    );
    expect(screen.getByTestId('analytics-window').textContent).toMatch(
      /^Window: \d{4}-\d\d-\d\d \d\d:\d\d–\d{4}-\d\d-\d\d \d\d:\d\d UTC$/,
    );
    expect(screen.getByTestId('analytics-comparison').textContent).toBe(
      'Comparison: 2026-01-09 20:06–2026-01-09 22:06 UTC',
    );
    expect(screen.getByTestId('analytics-comparison').textContent).not.toContain('2026-01-10');
    expect(screen.getByTestId('analytics-comparison').textContent).toMatch(
      /^Comparison: \d{4}-\d\d-\d\d \d\d:\d\d–\d{4}-\d\d-\d\d \d\d:\d\d UTC$/,
    );
    expect(screen.getByTestId('analytics-filters').textContent).toContain('provider=deepseek-api');
    expect(screen.getByTestId('analytics-filters').textContent).toContain('task_status=completed');
    expect(screen.getByTestId('analytics-evidence-legend').textContent).toBe(
      'Values are labelled Measured / Provider reported / Calculated / Estimated / Unknown; Unknown is never rendered as 0.',
    );

    const categoryIds = [...container.querySelectorAll('.sb-an-category')].map((node) =>
      node.getAttribute('data-testid'),
    );
    expect(categoryIds).toEqual([
      'analytics-category-overview',
      'analytics-category-tasks',
      'analytics-category-models',
      'analytics-category-providers',
      'analytics-category-agents',
      'analytics-category-context',
      'analytics-category-skills',
      'analytics-category-tools',
      'analytics-category-financial',
      'analytics-category-optimization',
      'analytics-category-system_resources',
    ]);
    expect(screen.getByTestId('analytics-category-list').textContent).toContain(
      'System resource use',
    );
    const records = screen.getByTestId('analytics-metric-overview-records');
    expect(records.textContent).toContain('Records');
    expect(records.textContent).toContain('Measured');
    expect(records.querySelector('.sb-an-pill .ph')?.getAttribute('aria-hidden')).toBe('true');
    expect(screen.getByTestId('analytics-metric-value-overview-records').textContent).toBe(
      '1280 count',
    );
    expect(screen.getByTestId('analytics-metric-comparison-overview-records').textContent).toBe(
      'Comparison: 1100 count',
    );
    expect(screen.getByTestId('analytics-metric-value-overview-input_tokens').textContent).toBe(
      '145000 tokens',
    );
    expect(
      screen.getByTestId('analytics-metric-comparison-overview-input_tokens').textContent,
    ).toBe('Comparison: 132000 tokens');

    const unknownMetric = screen.getByTestId('analytics-metric-system_resources-records');
    expect(unknownMetric.getAttribute('data-label')).toBe('unknown');
    const unknownMetricValue = screen.getByTestId(
      'analytics-metric-value-system_resources-records',
    );
    expect(unknownMetricValue.textContent).toBe('Unknown');
    expect(unknownMetricValue.textContent).not.toBe('0');
    expect(screen.queryByTestId('analytics-metric-comparison-system_resources-records')).toBeNull();
    const unknownBreakdown = screen.getByTestId(
      'analytics-breakdown-system_resources-resource:worker-16',
    );
    expect(unknownBreakdown.getAttribute('data-label')).toBe('unknown');
    expect(unknownBreakdown.querySelector('.sb-an-value')?.textContent).toBe('Unknown');
    expect(unknownBreakdown.querySelector('.sb-an-value')?.textContent).not.toBe('0');
    const unknownValues = [...container.querySelectorAll('[data-label="unknown"] .sb-an-value')];
    expect(unknownValues.length).toBeGreaterThan(0);
    expect(unknownValues.every((node) => node.textContent === 'Unknown')).toBe(true);

    const systemTruncated = screen.getByTestId('analytics-category-truncated-system_resources');
    expect(systemTruncated.getAttribute('data-truncated')).toBe('true');
    expect(systemTruncated.textContent).toBe(
      'Showing the first 16 breakdown rows; further rows are not included.',
    );
    expect(systemTruncated.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
    const overviewTruncated = screen.getByTestId('analytics-category-truncated-overview');
    expect(overviewTruncated.getAttribute('data-truncated')).toBe('false');
    expect(overviewTruncated.textContent).toBe(
      'Not truncated: all recorded breakdown rows are included.',
    );

    const readonlyNote = screen.getByTestId('analytics-readonly-note').textContent;
    expect(readonlyNote).toContain('Read-only analytics view');
    expect(readonlyNote).toContain('no model or network request');
    expect(readonlyNote).toContain('carried forward');
    expect(readonlyNote).toContain('no interactive filter, export, edit or delete control exists');
    expect(readonlyNote).toContain('Local simulation');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('renders explicit empty, truncated and absent states', () => {
    const emptyAnalytics: AnalyticsReadModel = {
      schema_version: 1,
      project_id: 'project-tidepool',
      captured_at: 1_768_004_000,
      window: { start_at: 1_767_996_400, end_at: 1_768_003_600 },
      comparison: null,
      filters: [],
      categories: [
        'overview',
        'tasks',
        'models',
        'providers',
        'agents',
        'context',
        'skills',
        'tools',
        'financial',
        'optimization',
        'system_resources',
      ].map((id) => ({
        id: id as AnalyticsReadModel['categories'][number]['id'],
        metrics: [],
        breakdown: [],
        truncated: false,
      })),
    };
    const emptyProject = structuredClone(fixture);
    emptyProject.analytics = emptyAnalytics;
    expect(validateShellFixture(emptyProject).ok).toBe(true);
    render(<Shell fixture={emptyProject} />);
    fireEvent.click(screen.getByTestId('view-analytics'));
    expect(screen.getByTestId('analytics-filters-empty').textContent).toBe('No filters recorded.');
    expect(screen.getByTestId('analytics-comparison').textContent).toBe(
      'No comparison period recorded.',
    );
    expect(screen.getByTestId('analytics-category-metrics-empty-overview').textContent).toBe(
      'No recorded metrics in this category.',
    );
    expect(screen.getByTestId('analytics-category-breakdown-empty-overview').textContent).toBe(
      'No recorded breakdown rows in this category.',
    );
    expect(screen.getByTestId('analytics-category-truncated-overview').textContent).toBe(
      'Not truncated: all recorded breakdown rows are included.',
    );
    cleanup();

    const truncatedProject = structuredClone(fixture);
    expect(validateShellFixture(truncatedProject).ok).toBe(true);
    render(<Shell fixture={truncatedProject} />);
    fireEvent.click(screen.getByTestId('view-analytics'));
    expect(screen.getByTestId('analytics-category-truncated-system_resources').textContent).toBe(
      'Showing the first 16 breakdown rows; further rows are not included.',
    );
    const breakdownRows = [
      ...screen
        .getByTestId('analytics-category-breakdown-system_resources')
        .querySelectorAll('.sb-an-breakdown'),
    ];
    expect(breakdownRows).toHaveLength(16);
    cleanup();

    render(<Shell fixture={{ ...fixture, analytics: null }} />);
    fireEvent.click(screen.getByTestId('view-analytics'));
    expect(screen.getByTestId('analytics-absent').textContent).toBe(
      'No analytics read model in this fixture.',
    );
    expect(screen.queryByTestId('analytics-categories')).toBeNull();
  });

  it('makes no network or model request when switching to the analytics view', () => {
    const fetchSpy = vi.fn();
    const xhrSpy = vi.fn();
    class FakeXmlHttpRequest {
      open(...args: unknown[]) {
        xhrSpy(...args);
      }
      send(...args: unknown[]) {
        xhrSpy(...args);
      }
    }
    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('XMLHttpRequest', FakeXmlHttpRequest);
    try {
      render(<Shell fixture={fixture} />);
      fireEvent.click(screen.getByTestId('view-analytics'));
      expect(screen.getByTestId('analytics-view')).toBeTruthy();
      expect(screen.getByTestId('analytics-category-list')).toBeTruthy();
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(xhrSpy).not.toHaveBeenCalled();
      fireEvent.click(screen.getByTestId('view-conversation'));
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(xhrSpy).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('fails closed on a canary-bearing payload without echoing it and renders the absent state', () => {
    const canary = 'canary-analytics-content-must-not-render';
    const malicious = {
      ...fixture,
      analytics: {
        ...(fixture.analytics as unknown as Record<string, unknown>),
        categories: (fixture.analytics?.categories ?? []).map((category, index) =>
          index === 0
            ? { ...category, prompt: canary, goal: canary, output: canary, reasoning: canary }
            : category,
        ),
      },
    } as unknown as typeof fixture;
    const validation = validateShellFixture(malicious);
    expect(validation).toEqual({ ok: false, label: 'interface_fixture_analytics' });
    expect(JSON.stringify(validation)).not.toContain(canary);

    const { container } = render(<Shell fixture={malicious} />);
    fireEvent.click(screen.getByTestId('view-analytics'));
    const unavailable = screen.getByTestId('analytics-unavailable');
    expect(unavailable).not.toBeNull();
    expect(unavailable.getAttribute('data-analytics-reason')).toBe('interface_analytics_payload');
    const scanTarget = screen.getByTestId('analytics-view');
    expect(scanTarget).not.toBeNull();
    expect(screen.queryByTestId('analytics-category-list')).toBeNull();
    expect(screen.queryByTestId('analytics-summary')).toBeNull();
    for (const serialized of [
      scanTarget.innerHTML,
      scanTarget.textContent ?? '',
      scanTarget.outerHTML,
      container.innerHTML,
      container.textContent ?? '',
      document.documentElement.outerHTML,
    ]) {
      expect(serialized).not.toContain(canary);
    }
    cleanup();

    const brokenSchema = {
      ...fixture,
      analytics: {
        ...(fixture.analytics as unknown as Record<string, unknown>),
        schema_version: 2,
      },
    } as unknown as typeof fixture;
    render(<Shell fixture={brokenSchema} />);
    fireEvent.click(screen.getByTestId('view-analytics'));
    expect(screen.getByTestId('analytics-unavailable').getAttribute('data-analytics-reason')).toBe(
      'interface_analytics_payload',
    );
    expect(screen.queryByTestId('analytics-categories')).toBeNull();
  });
});

describe('scheduler management view in jsdom', () => {
  it('renders triggers, schedule facts, plans and firings read-only', () => {
    const { container } = render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('view-scheduler').getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(screen.getByTestId('view-scheduler'));
    expect(screen.getByTestId('view-scheduler').getAttribute('aria-pressed')).toBe('true');
    const view = screen.getByTestId('scheduler-view');
    expect(within(view).queryAllByRole('button')).toHaveLength(0);
    expect(view.textContent).toContain('Scheduler (3)');
    expect(view.textContent).toContain('Local simulation');
    expect(view.textContent).toContain('Read-only fixture');
    expect(screen.getByTestId('scheduler-captured').textContent).toBe('Captured at 00:13 UTC');
    expect(screen.getByTestId('scheduler-trigger-count').textContent).toBe('3 recorded triggers');
    const summaryTruncated = screen.getByTestId('scheduler-triggers-truncated');
    expect(summaryTruncated.getAttribute('data-truncated')).toBe('false');
    expect(summaryTruncated.textContent).toBe('Not truncated: all recorded triggers are included.');
    expect(summaryTruncated.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');

    const triggerIds = [...container.querySelectorAll('.sb-sc-trigger')].map((node) =>
      node.getAttribute('data-testid'),
    );
    expect(triggerIds).toEqual([
      'scheduler-trigger-trigger-nightly-audit',
      'scheduler-trigger-trigger-noon-report',
      'scheduler-trigger-trigger-weekly-digest',
    ]);

    const nightlyState = screen.getByTestId('scheduler-trigger-state-trigger-nightly-audit');
    expect(nightlyState.getAttribute('data-state')).toBe('enabled');
    expect(nightlyState.textContent).toBe('Enabled');
    expect(nightlyState.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
    const nightlyKind = screen.getByTestId('scheduler-trigger-kind-trigger-nightly-audit');
    expect(nightlyKind.getAttribute('data-kind')).toBe('recurring');
    expect(nightlyKind.textContent).toBe('Recurring');
    expect(nightlyKind.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
    expect(screen.getByTestId('scheduler-trigger-state-trigger-noon-report').textContent).toBe(
      'Disabled',
    );
    expect(screen.getByTestId('scheduler-trigger-kind-trigger-noon-report').textContent).toBe(
      'One-time',
    );
    expect(screen.getByTestId('scheduler-trigger-state-trigger-weekly-digest').textContent).toBe(
      'Cancelled',
    );
    expect(screen.getByTestId('scheduler-trigger-kind-trigger-weekly-digest').textContent).toBe(
      'Interval',
    );

    expect(
      screen.getByTestId('scheduler-trigger-missed-policy-trigger-nightly-audit').textContent,
    ).toBe('Skip');
    expect(screen.getByTestId('scheduler-trigger-timezone-trigger-nightly-audit').textContent).toBe(
      'Europe/Berlin',
    );
    expect(
      screen.getByTestId('scheduler-trigger-local-date-trigger-nightly-audit').textContent,
    ).toBe('Not recorded.');
    expect(
      screen.getByTestId('scheduler-trigger-local-time-trigger-nightly-audit').textContent,
    ).toBe('03:30');
    expect(screen.getByTestId('scheduler-trigger-interval-trigger-nightly-audit').textContent).toBe(
      'Not recorded.',
    );
    expect(screen.getByTestId('scheduler-trigger-window-trigger-nightly-audit').textContent).toBe(
      '180–300 minutes',
    );
    expect(screen.getByTestId('scheduler-trigger-deadline-trigger-nightly-audit').textContent).toBe(
      '900 seconds',
    );
    expect(
      screen.getByTestId('scheduler-trigger-budget-total-trigger-nightly-audit').textContent,
    ).toBe('20000 tokens');
    expect(
      screen.getByTestId('scheduler-trigger-budget-per-firing-trigger-nightly-audit').textContent,
    ).toBe('2500 tokens');
    expect(
      screen.getByTestId('scheduler-trigger-budget-spent-trigger-nightly-audit').textContent,
    ).toBe('20000 tokens');
    expect(screen.getByTestId('scheduler-trigger-version-trigger-nightly-audit').textContent).toBe(
      '5',
    );
    expect(screen.getByTestId('scheduler-trigger-actor-trigger-nightly-audit').textContent).toBe(
      'owner',
    );
    expect(screen.getByTestId('scheduler-trigger-created-trigger-nightly-audit').textContent).toBe(
      '2026-01-08 23:06 UTC',
    );
    expect(screen.getByTestId('scheduler-trigger-updated-trigger-nightly-audit').textContent).toBe(
      '2026-01-09 22:36 UTC',
    );
    expect(
      screen.getByTestId('scheduler-trigger-last-slot-trigger-nightly-audit').textContent,
    ).toBe('2026-01-09 22:36 UTC');

    const planOutcome = screen.getByTestId('scheduler-plan-outcome-trigger-nightly-audit');
    expect(planOutcome.getAttribute('data-outcome')).toBe('would_refuse_budget');
    expect(planOutcome.textContent).toBe('Would refuse (budget)');
    expect(planOutcome.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
    expect(
      screen.getByTestId('scheduler-plan-scheduled-slot-trigger-nightly-audit').textContent,
    ).toBe('Scheduled slot: 2026-01-09 23:36 UTC');
    expect(screen.getByTestId('scheduler-plan-due-slots-trigger-nightly-audit').textContent).toBe(
      '1 due slot',
    );
    expect(screen.getByTestId('scheduler-trigger-actor-trigger-noon-report').textContent).toBe(
      'None',
    );
    expect(screen.getByTestId('scheduler-trigger-last-slot-trigger-noon-report').textContent).toBe(
      'No slot processed yet.',
    );
    expect(screen.getByTestId('scheduler-trigger-local-date-trigger-noon-report').textContent).toBe(
      '2026-01-12',
    );
    expect(screen.getByTestId('scheduler-trigger-local-time-trigger-noon-report').textContent).toBe(
      '12:00',
    );
    expect(screen.getByTestId('scheduler-trigger-window-trigger-noon-report').textContent).toBe(
      'Not recorded.',
    );
    expect(
      screen.getByTestId('scheduler-trigger-budget-total-trigger-noon-report').textContent,
    ).toBe('Not recorded.');
    expect(screen.getByTestId('scheduler-plan-outcome-trigger-noon-report').textContent).toBe(
      'Disabled',
    );
    expect(
      screen.getByTestId('scheduler-plan-scheduled-slot-trigger-noon-report').textContent,
    ).toBe('Scheduled slot: None');
    expect(screen.getByTestId('scheduler-plan-due-slots-trigger-noon-report').textContent).toBe(
      'No due slots.',
    );
    expect(screen.getByTestId('scheduler-plan-outcome-trigger-weekly-digest').textContent).toBe(
      'Cancelled',
    );
    expect(screen.getByTestId('scheduler-trigger-interval-trigger-weekly-digest').textContent).toBe(
      '604800 seconds',
    );
    expect(screen.getByTestId('scheduler-firings-empty-trigger-noon-report').textContent).toBe(
      'No recorded firings for this trigger.',
    );

    const nightlyFirings = screen.getByTestId('scheduler-firing-list-trigger-nightly-audit');
    expect(nightlyFirings.querySelectorAll('.sb-sc-firing')).toHaveLength(64);
    const firstFiring = screen.getByTestId('scheduler-firing-trigger-nightly-audit-1767884800');
    expect(firstFiring.getAttribute('data-outcome')).toBe('fired_coalesced');
    expect(
      screen.getByTestId('scheduler-firing-outcome-trigger-nightly-audit-1767884800').textContent,
    ).toBe('Fired (coalesced)');
    expect(
      screen.getByTestId('scheduler-firing-slot-trigger-nightly-audit-1767884800').textContent,
    ).toBe('2026-01-08 15:06 UTC');
    expect(
      screen.getByTestId('scheduler-firing-task-trigger-nightly-audit-1767884800').textContent,
    ).toBe('Task: trigger:16:project-tidepool:trigger-nightly-audit:1767884800');
    expect(
      screen.getByTestId('scheduler-firing-debit-trigger-nightly-audit-1767884800').textContent,
    ).toBe('Debit: 2500 tokens');
    expect(
      screen.getByTestId('scheduler-firing-recorded-trigger-nightly-audit-1767884800').textContent,
    ).toBe('Recorded at 2026-01-08 15:06 UTC');
    const lastFiring = screen.getByTestId('scheduler-firing-trigger-nightly-audit-1767998200');
    expect(lastFiring.getAttribute('data-outcome')).toBe('skipped_missed');
    expect(
      screen.getByTestId('scheduler-firing-outcome-trigger-nightly-audit-1767998200').textContent,
    ).toBe('Skipped (missed)');
    expect(
      screen.getByTestId('scheduler-firing-task-trigger-nightly-audit-1767998200').textContent,
    ).toBe('Task: None');
    expect(
      screen.getByTestId('scheduler-firing-debit-trigger-nightly-audit-1767998200').textContent,
    ).toBe('Debit: 0 tokens');
    const weeklyFiring = screen.getByTestId('scheduler-firing-trigger-weekly-digest-1767996400');
    expect(weeklyFiring.getAttribute('data-outcome')).toBe('fired');
    expect(
      screen.getByTestId('scheduler-firing-slot-trigger-weekly-digest-1767996400').textContent,
    ).toBe('2026-01-09 22:06 UTC');
    expect(
      screen.getByTestId('scheduler-firing-task-trigger-weekly-digest-1767996400').textContent,
    ).toBe('Task: trigger:16:project-tidepool:trigger-weekly-digest:1767996400');

    const nightlyTruncated = screen.getByTestId(
      'scheduler-firings-truncated-trigger-nightly-audit',
    );
    expect(nightlyTruncated.getAttribute('data-truncated')).toBe('true');
    expect(nightlyTruncated.textContent).toBe(
      'Showing the most recent 64 firings; older firings are not included.',
    );
    expect(nightlyTruncated.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
    const weeklyTruncated = screen.getByTestId('scheduler-firings-truncated-trigger-weekly-digest');
    expect(weeklyTruncated.getAttribute('data-truncated')).toBe('false');
    expect(weeklyTruncated.textContent).toBe('Not truncated: all recorded firings are included.');
    expect(container.querySelectorAll('.sb-sc-status')).toHaveLength(4);
    for (const statusLine of container.querySelectorAll('.sb-sc-status')) {
      expect(statusLine.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
      expect((statusLine.textContent ?? '').length).toBeGreaterThan(0);
    }
    const pills = [...container.querySelectorAll('.sb-sc-pill')];
    expect(pills.length).toBeGreaterThan(0);
    for (const pill of pills) {
      expect(pill.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
      expect((pill.textContent ?? '').length).toBeGreaterThan(0);
    }

    const readonlyNote = screen.getByTestId('scheduler-readonly-note').textContent;
    expect(readonlyNote).toContain('Read-only scheduler view');
    expect(readonlyNote).toContain('no model or network request');
    expect(readonlyNote).toContain('carried forward');
    expect(readonlyNote).toContain('explicit host tick and dry run');
    expect(readonlyNote).toContain(
      'no create, update, activate, pause, cancel, tick, dry-run, delete or edit control exists',
    );
    expect(readonlyNote).toContain('Local simulation');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('renders explicit empty, truncated and absent states', () => {
    const emptyScheduler: SchedulerReadModel = {
      schema_version: 1,
      project_id: 'project-tidepool',
      captured_at: 1_768_004_000,
      triggers: [],
      triggers_truncated: false,
    };
    const emptyProject = structuredClone(fixture);
    emptyProject.scheduler = emptyScheduler;
    expect(validateShellFixture(emptyProject).ok).toBe(true);
    render(<Shell fixture={emptyProject} />);
    fireEvent.click(screen.getByTestId('view-scheduler'));
    expect(screen.getByTestId('scheduler-trigger-count').textContent).toBe('0 recorded triggers');
    expect(screen.getByTestId('scheduler-triggers-empty').textContent).toBe(
      'No recorded triggers in this project.',
    );
    expect(screen.getByTestId('scheduler-triggers-truncated').textContent).toBe(
      'Not truncated: all recorded triggers are included.',
    );
    cleanup();

    const truncatedProject = structuredClone(fixture);
    const templateTrigger = structuredClone(fixture.scheduler!.triggers[1]!);
    truncatedProject.scheduler = {
      schema_version: 1,
      project_id: 'project-tidepool',
      captured_at: 1_768_004_000,
      triggers: Array.from({ length: 16 }, (_, index) => ({
        ...structuredClone(templateTrigger),
        trigger_id: `trigger-${String(index).padStart(2, '0')}`,
      })),
      triggers_truncated: true,
    };
    expect(validateShellFixture(truncatedProject).ok).toBe(true);
    render(<Shell fixture={truncatedProject} />);
    fireEvent.click(screen.getByTestId('view-scheduler'));
    const triggersTruncated = screen.getByTestId('scheduler-triggers-truncated');
    expect(triggersTruncated.getAttribute('data-truncated')).toBe('true');
    expect(triggersTruncated.textContent).toBe(
      'Showing the first 16 triggers; further triggers are not included.',
    );
    expect(screen.getByTestId('scheduler-trigger-count').textContent).toBe('16 recorded triggers');
    expect(screen.getAllByTestId(/^scheduler-trigger-trigger-/)).toHaveLength(16);
    cleanup();

    render(<Shell fixture={{ ...fixture, scheduler: null }} />);
    fireEvent.click(screen.getByTestId('view-scheduler'));
    expect(screen.getByTestId('scheduler-absent').textContent).toBe(
      'No scheduler read model in this fixture.',
    );
    expect(screen.queryByTestId('scheduler-triggers')).toBeNull();
  });

  it('makes no network or model request when switching to the scheduler view', () => {
    const fetchSpy = vi.fn();
    const xhrSpy = vi.fn();
    class FakeXmlHttpRequest {
      open(...args: unknown[]) {
        xhrSpy(...args);
      }
      send(...args: unknown[]) {
        xhrSpy(...args);
      }
    }
    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('XMLHttpRequest', FakeXmlHttpRequest);
    try {
      render(<Shell fixture={fixture} />);
      fireEvent.click(screen.getByTestId('view-scheduler'));
      expect(screen.getByTestId('scheduler-view')).toBeTruthy();
      expect(screen.getByTestId('scheduler-trigger-list')).toBeTruthy();
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(xhrSpy).not.toHaveBeenCalled();
      fireEvent.click(screen.getByTestId('view-conversation'));
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(xhrSpy).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('fails closed on a canary-bearing payload without echoing it and renders the malformed unavailable state', () => {
    const canary = 'canary-scheduler-template-must-not-render';
    const malicious = {
      ...fixture,
      scheduler: {
        ...(fixture.scheduler as unknown as Record<string, unknown>),
        triggers: (fixture.scheduler?.triggers ?? []).map((trigger, index) =>
          index === 0
            ? {
                ...trigger,
                template: canary,
                prompt: canary,
                goal: canary,
                instructions: canary,
                content: canary,
                secret: canary,
              }
            : trigger,
        ),
      },
    } as unknown as typeof fixture;
    const validation = validateShellFixture(malicious);
    expect(validation).toEqual({ ok: false, label: 'interface_fixture_scheduler' });
    expect(JSON.stringify(validation)).not.toContain(canary);

    const { container } = render(<Shell fixture={malicious} />);
    fireEvent.click(screen.getByTestId('view-scheduler'));
    const unavailable = screen.getByTestId('scheduler-unavailable');
    expect(unavailable).not.toBeNull();
    expect(unavailable.getAttribute('role')).toBe('alert');
    expect(screen.getByRole('alert')).toBe(unavailable);
    expect(unavailable.textContent).toContain('interface_scheduler_payload');
    expect(unavailable.getAttribute('data-scheduler-reason')).toBe('interface_scheduler_payload');
    const scanTarget = screen.getByTestId('scheduler-view');
    expect(scanTarget).not.toBeNull();
    expect(screen.queryByTestId('scheduler-trigger-list')).toBeNull();
    expect(screen.queryByTestId('scheduler-summary')).toBeNull();
    for (const serialized of [
      scanTarget.innerHTML,
      scanTarget.textContent ?? '',
      scanTarget.outerHTML,
      container.innerHTML,
      container.textContent ?? '',
      document.documentElement.outerHTML,
    ]) {
      expect(serialized).not.toContain(canary);
    }
    for (const element of [scanTarget, ...scanTarget.querySelectorAll('*')]) {
      for (const attribute of element.attributes) {
        expect(attribute.value).not.toContain(canary);
      }
    }
    cleanup();

    const brokenSchema = {
      ...fixture,
      scheduler: {
        ...(fixture.scheduler as unknown as Record<string, unknown>),
        schema_version: 2,
      },
    } as unknown as typeof fixture;
    render(<Shell fixture={brokenSchema} />);
    fireEvent.click(screen.getByTestId('view-scheduler'));
    expect(screen.getByTestId('scheduler-unavailable').getAttribute('data-scheduler-reason')).toBe(
      'interface_scheduler_payload',
    );
    expect(screen.getByTestId('scheduler-unavailable').getAttribute('role')).toBe('alert');
    expect(screen.getByRole('alert').textContent).toContain('interface_scheduler_payload');
    expect(screen.queryByTestId('scheduler-triggers')).toBeNull();
  });

  it('keeps the scheduler switcher keyboard-focusable and preserves the view across presets, scenarios and reset', () => {
    render(<Shell fixture={fixture} />);
    const switcher = screen.getByTestId('view-scheduler');
    expect(switcher.tagName).toBe('BUTTON');
    expect(switcher.getAttribute('type')).toBe('button');
    expect((switcher as HTMLButtonElement).disabled).toBe(false);
    expect(switcher.getAttribute('aria-pressed')).toBe('false');
    switcher.focus();
    expect(document.activeElement).toBe(switcher);
    fireEvent.click(switcher);
    expect(switcher.getAttribute('aria-pressed')).toBe('true');
    for (const preset of ['focus', 'control-center', 'workbench'] as const) {
      fireEvent.click(screen.getByTestId(`layout-preset-${preset}`));
      expect(screen.getByTestId('view-scheduler').getAttribute('aria-pressed')).toBe('true');
      expect(screen.getByTestId('scheduler-view')).toBeTruthy();
    }
    fireEvent.click(screen.getByTestId('scenario-coding'));
    expect(screen.getByTestId('view-scheduler').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('scheduler-view')).toBeTruthy();
    expect(screen.getByTestId('pending-approval').textContent).toContain('Pending approval');
    fireEvent.click(screen.getByText('Reset scenario'));
    expect(screen.getByTestId('view-conversation').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('thread')).toBeTruthy();
  });
});

describe('optimization management view in jsdom', () => {
  it('renders proposals, metrics, checks, approvals and history read-only', () => {
    const { container } = render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('view-optimization').getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(screen.getByTestId('view-optimization'));
    expect(screen.getByTestId('view-optimization').getAttribute('aria-pressed')).toBe('true');
    const view = screen.getByTestId('optimization-view');
    expect(within(view).queryAllByRole('button')).toHaveLength(0);
    expect(view.textContent).toContain('Optimization (3)');
    expect(view.textContent).toContain('Local simulation');
    expect(view.textContent).toContain('Read-only fixture');
    expect(screen.getByTestId('optimization-captured').textContent).toBe('Captured at 00:13 UTC');

    const mode = screen.getByTestId('optimization-mode');
    expect(mode.getAttribute('data-mode')).toBe('suggest');
    expect(mode.textContent).toBe('Optimizer mode: Suggest');
    expect(mode.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
    expect(screen.getByTestId('optimization-mode-note').textContent).toContain(
      'Suggest is the default optimizer mode; proposals never change configuration without explicit approval.',
    );
    const legend = screen.getByTestId('optimization-legend').textContent;
    expect(legend).toContain('Measured / Provider reported / Calculated / Estimated / Unknown');
    expect(legend).toContain('Unknown is never rendered as 0');

    expect(screen.getByTestId('optimization-proposal-count').textContent).toBe(
      '3 recorded proposals',
    );
    const summaryTruncated = screen.getByTestId('optimization-proposals-truncated');
    expect(summaryTruncated.getAttribute('data-truncated')).toBe('false');
    expect(summaryTruncated.textContent).toBe(
      'Not truncated: all recorded proposals are included.',
    );
    expect(summaryTruncated.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');

    const proposalIds = [...container.querySelectorAll('.sb-opt-proposal')].map((node) =>
      node.getAttribute('data-testid'),
    );
    expect(proposalIds).toEqual([
      'optimization-proposal-proposal-instructions-dedupe',
      'optimization-proposal-proposal-routing-guard',
      'optimization-proposal-proposal-skills-refresh',
    ]);

    const first = 'proposal-instructions-dedupe';
    expect(screen.getByTestId(`optimization-proposal-status-${first}`).textContent).toBe('Adopted');
    expect(
      screen.getByTestId(`optimization-proposal-status-${first}`).getAttribute('data-status'),
    ).toBe('adopted');
    expect(screen.getByTestId(`optimization-proposal-target-${first}`).textContent).toBe(
      'Instructions',
    );
    expect(screen.getByTestId(`optimization-proposal-risk-${first}`).textContent).toBe('Low');
    expect(screen.getByTestId(`optimization-proposal-evidence-${first}`).textContent).toBe(
      'Measured',
    );
    expect(screen.getByTestId(`optimization-proposal-revision-${first}`).textContent).toBe('3');
    expect(screen.getByTestId(`optimization-proposal-reversible-${first}`).textContent).toBe('Yes');
    expect(screen.getByTestId(`optimization-proposal-objective-${first}`).textContent).toBe(
      'Remove duplicated project instructions.',
    );
    expect(screen.getByTestId(`optimization-proposal-scope-${first}`).textContent).toBe(
      'Project instruction file',
    );
    expect(screen.getByTestId(`optimization-metric-value-${first}-baseline`).textContent).toBe(
      '120 count',
    );
    expect(screen.getByTestId(`optimization-metric-label-${first}-baseline`).textContent).toBe(
      'Measured',
    );
    expect(
      screen.getByTestId(`optimization-metric-value-${first}-expected-benefit`).textContent,
    ).toBe('35 percent');
    expect(
      screen.getByTestId(`optimization-metric-label-${first}-expected-benefit`).textContent,
    ).toBe('Estimated');
    expect(
      screen.getByTestId(`optimization-metric-value-${first}-measured-benefit`).textContent,
    ).toBe('28 percent');
    expect(screen.getByTestId(`optimization-metric-value-${first}-overhead`).textContent).toBe(
      '1200 tokens',
    );
    expect(screen.getByTestId(`optimization-metric-label-${first}-overhead`).textContent).toBe(
      'Calculated',
    );
    expect(screen.getByTestId(`optimization-check-outcome-${first}-check-build`).textContent).toBe(
      'Passed',
    );
    expect(
      screen.getByTestId(`optimization-check-outcome-${first}-check-regression`).textContent,
    ).toBe('Failed');
    expect(screen.getByTestId(`optimization-approval-state-${first}`).textContent).toBe('Approved');
    expect(screen.getByTestId(`optimization-approval-actor-${first}`).textContent).toBe(
      'Actor: owner',
    );
    expect(screen.getByTestId(`optimization-rollback-plan-${first}`).textContent).toBe(
      'Rollback plan: Restore the previous project instruction set.',
    );
    expect(screen.getByTestId(`optimization-rollback-available-${first}`).textContent).toBe(
      'Rollback available: Yes',
    );
    expect(screen.getByTestId(`optimization-updated-${first}`).textContent).toBe(
      'Updated 2026-01-09 22:06 UTC',
    );
    const historyRows = screen
      .getByTestId(`optimization-history-list-${first}`)
      .querySelectorAll('.sb-opt-history-row');
    expect(historyRows).toHaveLength(3);
    expect(screen.getByTestId(`optimization-history-status-${first}-1`).textContent).toBe(
      'Proposed',
    );
    expect(screen.getByTestId(`optimization-history-status-${first}-2`).textContent).toBe(
      'Testing',
    );
    expect(screen.getByTestId(`optimization-history-status-${first}-3`).textContent).toBe(
      'Adopted',
    );
    expect(screen.getByTestId(`optimization-history-recorded-${first}-1`).textContent).toBe(
      '2026-01-08 23:06 UTC',
    );
    expect(screen.getByTestId(`optimization-history-recorded-${first}-3`).textContent).toBe(
      '2026-01-09 22:06 UTC',
    );

    const second = 'proposal-routing-guard';
    expect(screen.getByTestId(`optimization-proposal-status-${second}`).textContent).toBe(
      'Deferred',
    );
    expect(screen.getByTestId(`optimization-proposal-target-${second}`).textContent).toBe(
      'Routing',
    );
    expect(screen.getByTestId(`optimization-proposal-risk-${second}`).textContent).toBe('High');
    expect(screen.getByTestId(`optimization-proposal-evidence-${second}`).textContent).toBe(
      'Calculated',
    );
    expect(screen.getByTestId(`optimization-metric-value-${second}-baseline`).textContent).toBe(
      '40 seconds',
    );
    const unknownValue = screen.getByTestId(`optimization-metric-value-${second}-measured-benefit`);
    expect(unknownValue.textContent).toBe('Unknown');
    expect(unknownValue.textContent).not.toBe('0');
    expect(
      screen.getByTestId(`optimization-metric-label-${second}-measured-benefit`).textContent,
    ).toBe('Unknown');
    expect(screen.getByTestId(`optimization-metric-value-${second}-overhead`).textContent).toBe(
      '250 micros',
    );
    expect(
      screen.getByTestId(`optimization-check-outcome-${second}-check-latency`).textContent,
    ).toBe('Not run');
    expect(
      screen.getByTestId(`optimization-check-outcome-${second}-check-quality`).textContent,
    ).toBe('Blocked');
    expect(screen.getByTestId(`optimization-approval-state-${second}`).textContent).toBe('Denied');
    expect(screen.getByTestId(`optimization-approval-actor-${second}`).textContent).toBe(
      'Actor: owner',
    );
    expect(screen.getByTestId(`optimization-rollback-plan-${second}`).textContent).toBe(
      'Rollback plan: Keep the recorded routing order unchanged.',
    );
    expect(screen.getByTestId(`optimization-history-status-${second}-2`).textContent).toBe(
      'Deferred',
    );

    const third = 'proposal-skills-refresh';
    expect(screen.getByTestId(`optimization-proposal-status-${third}`).textContent).toBe(
      'Proposed',
    );
    expect(screen.getByTestId(`optimization-proposal-target-${third}`).textContent).toBe('Skills');
    expect(screen.getByTestId(`optimization-proposal-risk-${third}`).textContent).toBe('Medium');
    expect(screen.getByTestId(`optimization-proposal-evidence-${third}`).textContent).toBe(
      'Provider reported',
    );
    expect(screen.getByTestId(`optimization-proposal-reversible-${third}`).textContent).toBe('No');
    expect(screen.getByTestId(`optimization-metric-value-${third}-baseline`).textContent).toBe(
      '2400 tokens',
    );
    expect(
      screen.getByTestId(`optimization-metric-value-${third}-expected-benefit`).textContent,
    ).toBe('Unknown');
    expect(
      screen.getByTestId(`optimization-metric-value-${third}-measured-benefit`).textContent,
    ).toBe('Unknown');
    expect(screen.getByTestId(`optimization-metric-value-${third}-overhead`).textContent).toBe(
      '600 tokens',
    );
    expect(screen.getByTestId(`optimization-checks-empty-${third}`).textContent).toBe(
      'No regression checks recorded.',
    );
    expect(screen.getByTestId(`optimization-approval-state-${third}`).textContent).toBe('Pending');
    expect(screen.getByTestId(`optimization-approval-actor-${third}`).textContent).toBe(
      'Actor: None',
    );
    expect(screen.getByTestId(`optimization-rollback-available-${third}`).textContent).toBe(
      'Rollback available: No',
    );
    expect(screen.getByTestId(`optimization-history-empty-${third}`).textContent).toBe(
      'No recorded history.',
    );

    expect(container.querySelectorAll('.sb-opt-status')).toHaveLength(1);
    for (const statusLine of container.querySelectorAll('.sb-opt-status')) {
      expect(statusLine.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
      expect((statusLine.textContent ?? '').length).toBeGreaterThan(0);
    }
    const pills = [...container.querySelectorAll('.sb-opt-pill')];
    expect(pills.length).toBeGreaterThan(0);
    for (const pill of pills) {
      expect(pill.querySelector('.ph')?.getAttribute('aria-hidden')).toBe('true');
      expect((pill.textContent ?? '').length).toBeGreaterThan(0);
    }

    const readonlyNote = screen.getByTestId('optimization-readonly-note').textContent;
    expect(readonlyNote).toContain('Read-only optimization view');
    expect(readonlyNote).toContain('no model or network request');
    expect(readonlyNote).toContain('carried forward');
    expect(readonlyNote).toContain(
      'proposal controls (approve, reject, defer, test, disable, roll back)',
    );
    expect(readonlyNote).toContain('WP14 evaluation and regression backend');
    expect(readonlyNote).toContain('WP14 is not implemented (fixture-only read model)');
    expect(readonlyNote).toContain(
      'no approve, reject, defer, test, disable, roll back, apply, edit, create or delete control exists',
    );
    expect(readonlyNote).toContain('Local simulation');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });

  it('renders explicit empty, truncated and absent states', () => {
    const emptyOptimization: OptimizationReadModel = {
      schema_version: 1,
      project_id: 'project-tidepool',
      captured_at: 1_768_004_000,
      mode: 'suggest',
      proposals: [],
      proposals_truncated: false,
    };
    const emptyProject = structuredClone(fixture);
    emptyProject.optimization = emptyOptimization;
    expect(validateShellFixture(emptyProject).ok).toBe(true);
    render(<Shell fixture={emptyProject} />);
    fireEvent.click(screen.getByTestId('view-optimization'));
    expect(screen.getByTestId('optimization-proposal-count').textContent).toBe(
      '0 recorded proposals',
    );
    expect(screen.getByTestId('optimization-proposals-empty').textContent).toBe(
      'No recorded optimization proposals in this project.',
    );
    expect(screen.getByTestId('optimization-proposals-truncated').textContent).toBe(
      'Not truncated: all recorded proposals are included.',
    );
    cleanup();

    const truncatedProject = structuredClone(fixture);
    const templateProposal = structuredClone(fixture.optimization!.proposals[1]!);
    truncatedProject.optimization = {
      schema_version: 1,
      project_id: 'project-tidepool',
      captured_at: 1_768_004_000,
      mode: 'suggest',
      proposals: Array.from({ length: 16 }, (_, index) => ({
        ...structuredClone(templateProposal),
        proposal_id: `proposal-${String(index).padStart(2, '0')}`,
      })),
      proposals_truncated: true,
    };
    expect(validateShellFixture(truncatedProject).ok).toBe(true);
    render(<Shell fixture={truncatedProject} />);
    fireEvent.click(screen.getByTestId('view-optimization'));
    const proposalsTruncated = screen.getByTestId('optimization-proposals-truncated');
    expect(proposalsTruncated.getAttribute('data-truncated')).toBe('true');
    expect(proposalsTruncated.textContent).toBe(
      'Showing the first 16 proposals; further proposals are not included.',
    );
    expect(screen.getByTestId('optimization-proposal-count').textContent).toBe(
      '16 recorded proposals',
    );
    expect(screen.getAllByTestId(/^optimization-proposal-proposal-/)).toHaveLength(16);
    cleanup();

    render(<Shell fixture={{ ...fixture, optimization: null }} />);
    fireEvent.click(screen.getByTestId('view-optimization'));
    expect(screen.getByTestId('optimization-absent').textContent).toBe(
      'No optimization read model in this fixture.',
    );
    expect(screen.queryByTestId('optimization-proposals')).toBeNull();
  });

  it('makes no network or model request when switching to the optimization view', () => {
    const fetchSpy = vi.fn();
    const xhrSpy = vi.fn();
    class FakeXmlHttpRequest {
      open(...args: unknown[]) {
        xhrSpy(...args);
      }
      send(...args: unknown[]) {
        xhrSpy(...args);
      }
    }
    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('XMLHttpRequest', FakeXmlHttpRequest);
    try {
      render(<Shell fixture={fixture} />);
      fireEvent.click(screen.getByTestId('view-optimization'));
      expect(screen.getByTestId('optimization-view')).toBeTruthy();
      expect(screen.getByTestId('optimization-proposal-list')).toBeTruthy();
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(xhrSpy).not.toHaveBeenCalled();
      fireEvent.click(screen.getByTestId('view-conversation'));
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(xhrSpy).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('fails closed on a canary-bearing payload without echoing it and renders the malformed unavailable state', () => {
    const canary = 'canary-optimization-content-must-not-render';
    const malicious = {
      ...fixture,
      optimization: {
        ...(fixture.optimization as unknown as Record<string, unknown>),
        proposals: (fixture.optimization?.proposals ?? []).map((proposal, index) =>
          index === 0
            ? {
                ...proposal,
                instructions: canary,
                skill_body: canary,
                prompt: canary,
                goal: canary,
                diff: canary,
                content: canary,
                output: canary,
                reasoning: canary,
                message: canary,
                secret: canary,
                token: canary,
              }
            : proposal,
        ),
      },
    } as unknown as typeof fixture;
    const validation = validateShellFixture(malicious);
    expect(validation).toEqual({ ok: false, label: 'interface_fixture_optimization' });
    expect(JSON.stringify(validation)).not.toContain(canary);

    const { container } = render(<Shell fixture={malicious} />);
    fireEvent.click(screen.getByTestId('view-optimization'));
    const unavailable = screen.getByTestId('optimization-unavailable');
    expect(unavailable).not.toBeNull();
    expect(unavailable.getAttribute('role')).toBe('alert');
    expect(screen.getByRole('alert')).toBe(unavailable);
    expect(unavailable.textContent).toContain('interface_optimization_payload');
    expect(unavailable.getAttribute('data-optimization-reason')).toBe(
      'interface_optimization_payload',
    );
    const scanTarget = screen.getByTestId('optimization-view');
    expect(scanTarget).not.toBeNull();
    expect(screen.queryByTestId('optimization-proposal-list')).toBeNull();
    expect(screen.queryByTestId('optimization-summary')).toBeNull();
    for (const serialized of [
      scanTarget.innerHTML,
      scanTarget.textContent ?? '',
      scanTarget.outerHTML,
      container.innerHTML,
      container.textContent ?? '',
      document.documentElement.outerHTML,
    ]) {
      expect(serialized).not.toContain(canary);
    }
    for (const element of [scanTarget, ...scanTarget.querySelectorAll('*')]) {
      for (const attribute of element.attributes) {
        expect(attribute.value).not.toContain(canary);
      }
    }
    cleanup();

    const brokenSchema = {
      ...fixture,
      optimization: {
        ...(fixture.optimization as unknown as Record<string, unknown>),
        schema_version: 2,
      },
    } as unknown as typeof fixture;
    render(<Shell fixture={brokenSchema} />);
    fireEvent.click(screen.getByTestId('view-optimization'));
    expect(
      screen.getByTestId('optimization-unavailable').getAttribute('data-optimization-reason'),
    ).toBe('interface_optimization_payload');
    expect(screen.getByTestId('optimization-unavailable').getAttribute('role')).toBe('alert');
    expect(screen.getByRole('alert').textContent).toContain('interface_optimization_payload');
    expect(screen.queryByTestId('optimization-proposals')).toBeNull();
  });

  it('keeps the optimization switcher keyboard-focusable and preserves the view across presets, scenarios and reset', () => {
    render(<Shell fixture={fixture} />);
    const switcher = screen.getByTestId('view-optimization');
    expect(switcher.tagName).toBe('BUTTON');
    expect(switcher.getAttribute('type')).toBe('button');
    expect((switcher as HTMLButtonElement).disabled).toBe(false);
    expect(switcher.getAttribute('aria-pressed')).toBe('false');
    switcher.focus();
    expect(document.activeElement).toBe(switcher);
    fireEvent.click(switcher);
    expect(switcher.getAttribute('aria-pressed')).toBe('true');
    for (const preset of ['focus', 'control-center', 'workbench'] as const) {
      fireEvent.click(screen.getByTestId(`layout-preset-${preset}`));
      expect(screen.getByTestId('view-optimization').getAttribute('aria-pressed')).toBe('true');
      expect(screen.getByTestId('optimization-view')).toBeTruthy();
    }
    fireEvent.click(screen.getByTestId('scenario-coding'));
    expect(screen.getByTestId('view-optimization').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('optimization-view')).toBeTruthy();
    expect(screen.getByTestId('pending-approval').textContent).toContain('Pending approval');
    fireEvent.click(screen.getByText('Reset scenario'));
    expect(screen.getByTestId('view-conversation').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('thread')).toBeTruthy();
  });
});
