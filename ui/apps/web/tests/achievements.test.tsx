import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  ACHIEVEMENTS_PAYLOAD_INVALID,
  ACHIEVEMENT_GOALS,
  AchievementToast,
  LAYOUT_STORAGE_KEY,
  Shell,
  achievementUnseenGoals,
  parseAchievementPage,
  type ShellFixture,
} from '@impkeeper/design-system';
import { fixture, hiddenReasoningMarker } from '../src/fixtures';
import { clickSetting } from './settings';

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
});

const AUTHORITY_BUTTONS =
  /^(approve|deny|pause|stop|cancel|resume|steer|retry|reorder|reassign|inspect|follow|replay)\b/i;
const AUTHORITY_BUTTON_SELECTOR =
  'button, [role="button"], input[type="button"], input[type="submit"], input[type="reset"]';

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

function authorityButtons(container: HTMLElement): Element[] {
  return Array.from(container.querySelectorAll(AUTHORITY_BUTTON_SELECTOR)).filter((button) => {
    const label = accessibleName(button);
    if (!AUTHORITY_BUTTONS.test(label)) {
      return false;
    }
    const control = button.getAttribute('data-office-control');
    if (control === 'motion' || control === 'jump-live') {
      return !(
        button.getAttribute('data-testid') ===
          (control === 'motion' ? 'office-motion-toggle' : 'office-jump-live') &&
        ['Pause motion', 'Resume motion', 'Jump to live'].includes(label)
      );
    }
    return true;
  });
}

function openAchievementsPage(): void {
  fireEvent.click(screen.getByTestId('profile-entry'));
  fireEvent.click(screen.getByTestId('open-achievements'));
}

describe('app-wide achievements in jsdom', () => {
  it('renders the profile entry unseen marker, profile menu summary and Achievements page', () => {
    const { container } = render(<Shell fixture={fixture} />);
    const entry = screen.getByTestId('profile-entry');
    expect(accessibleName(entry)).toContain('Profile');
    expect(accessibleName(entry)).toContain('2 unseen');
    expect(entry.getAttribute('aria-haspopup')).toBe('true');
    expect(entry.getAttribute('aria-controls')).toBeNull();
    expect(screen.getByTestId('profile-unseen-marker').textContent).toContain('2 unseen');
    expect(entry.getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(entry);
    expect(entry.getAttribute('aria-controls')).toBe('profile-menu');
    expect(entry.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByTestId('profile-menu').getAttribute('aria-label')).toBe('Profile menu');
    expect(screen.getByTestId('profile-id').textContent).toBe('Profile owner-profile');
    expect(screen.getByTestId('profile-summary').textContent).toBe('3 of 17 unlocked');
    expect(screen.getByTestId('profile-menu-unseen').textContent).toContain(
      'Unseen achievements: 2',
    );
    fireEvent.click(screen.getByTestId('open-achievements'));
    expect(screen.queryByTestId('profile-menu')).toBeNull();
    expect(screen.getByTestId('achievements-page')).toBeTruthy();
    expect(screen.getByTestId('achievements-heading').textContent).toBe('Achievements');
    expect(document.activeElement).toBe(screen.getByTestId('achievements-heading'));
    expect(screen.getByTestId('achievements-summary').textContent).toContain('3 of 17 unlocked');
    expect(screen.getByTestId('achievements-unseen').textContent).toContain(
      'Unseen achievements: 2',
    );
    expect(screen.getByTestId('owner-interactions-empty').textContent).toBe(
      'No owner interactions recorded in this session.',
    );
    expect(authorityButtons(container)).toHaveLength(0);
    fireEvent.click(screen.getByTestId('close-achievements'));
    expect(screen.queryByTestId('achievements-page')).toBeNull();
    expect(document.activeElement).toBe(screen.getByTestId('profile-entry'));
  });

  it('renders visible goals in order with hidden masks, timestamps and bounded progress only', () => {
    const { container } = render(<Shell fixture={fixture} />);
    openAchievementsPage();
    const goals = screen.getByTestId('achievement-goals');
    expect(goals.querySelectorAll('li')).toHaveLength(17);
    expect(
      Array.from(goals.querySelectorAll('li')).map((row) => row.getAttribute('data-testid')),
    ).toEqual([
      'achievement-goal-first-light',
      'achievement-goal-steady-hands',
      'achievement-goal-four-desks',
      'achievement-goal-team-lead',
      'achievement-goal-long-haul',
      'achievement-goal-pass-the-baton',
      'achievement-goal-look-before-leaping',
      'achievement-goal-within-budget',
      'achievement-goal-another-road',
      'achievement-goal-steering-wheel',
      'achievement-goal-receipt-reader',
      'achievement-goal-hidden_1',
      'achievement-goal-hidden_2',
      'achievement-goal-hidden_3',
      'achievement-goal-hidden_4',
      'achievement-goal-hidden_5',
      'achievement-goal-hidden_6',
    ]);
    expect(screen.getByTestId('achievement-goal-first-light').textContent).toContain('First Light');
    expect(screen.getByTestId('achievement-goal-first-light').textContent).toContain('Unlocked');
    expect(
      screen
        .getByTestId('achievement-goal-first-light')
        .querySelector('.ph')
        ?.getAttribute('aria-hidden'),
    ).toBe('true');
    expect(screen.getByTestId('achievement-unlocked-at-first-light').textContent).toMatch(
      /^Unlocked at 2026-01-10 \d{2}:\d{2} UTC$/,
    );
    expect(screen.getByTestId('achievement-progress-steady-hands').textContent).toBe(
      'Progress 3 of 10',
    );
    expect(screen.getByTestId('achievement-progress-four-desks').textContent).toBe(
      'Progress 2 of 4',
    );
    expect(screen.queryByTestId('achievement-progress-first-light')).toBeNull();
    expect(screen.queryByTestId('achievement-progress-team-lead')).toBeNull();
    for (let index = 1; index <= 5; index += 1) {
      const masked = screen.getByTestId(`achievement-goal-hidden_${index}`);
      expect(masked.textContent).toContain('???');
      expect(masked.textContent).toContain('Locked');
      expect(masked.textContent).not.toMatch(
        /Night Shift|Curious Colleague|Fine Print|Red Button|Clean Recovery/,
      );
    }
    const hiddenText = goals.textContent ?? '';
    expect(hiddenText).not.toContain('Night Shift');
    expect(hiddenText).not.toContain('Curious Colleague');
    expect(hiddenText).not.toContain('Fine Print');
    expect(hiddenText).not.toContain('Red Button');
    expect(hiddenText).not.toContain('Clean Recovery');
    expect(screen.getByTestId('achievement-goal-hidden_6').textContent).toContain('Time Traveller');
    expect(screen.getByTestId('achievement-goal-hidden_6').textContent).toContain('Unlocked');
    expect(screen.getByTestId('achievement-goal-hidden_6').textContent).not.toContain('???');
    for (const leak of [
      'night-shift',
      'curious-colleague',
      'fine-print',
      'red-button',
      'clean-recovery',
      'Night Shift',
      'Curious Colleague',
      'Fine Print',
      'Red Button',
      'Clean Recovery',
    ]) {
      expect(container.innerHTML).not.toContain(leak);
    }
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
    expect(authorityButtons(container)).toHaveLength(0);
  });

  it('fails closed on a malformed achievements read model and renders the absent state', () => {
    const malformed = structuredClone(fixture) as unknown as Record<string, unknown>;
    const goals = (malformed.achievements as Record<string, unknown>).goals as Record<
      string,
      unknown
    >[];
    goals[11]!.name = 'Night Shift';
    const { container, unmount } = render(<Shell fixture={malformed as unknown as ShellFixture} />);
    fireEvent.click(screen.getByTestId('profile-entry'));
    expect(screen.getByTestId('profile-menu-error').textContent).toContain(
      ACHIEVEMENTS_PAYLOAD_INVALID,
    );
    expect(screen.queryByTestId('profile-summary')).toBeNull();
    fireEvent.click(screen.getByTestId('open-achievements'));
    const error = screen.getByTestId('achievements-error');
    expect(error.getAttribute('role')).toBe('alert');
    expect(error.textContent).toContain(ACHIEVEMENTS_PAYLOAD_INVALID);
    expect(screen.queryByTestId('achievement-goals')).toBeNull();
    expect(container.textContent).not.toContain('Night Shift');
    unmount();

    render(<Shell fixture={{ ...fixture, achievements: null }} />);
    fireEvent.click(screen.getByTestId('profile-entry'));
    expect(screen.getByTestId('profile-menu-absent').textContent).toBe(
      'No achievements read model in this fixture.',
    );
    fireEvent.click(screen.getByTestId('open-achievements'));
    expect(screen.getByTestId('achievements-absent').textContent).toBe(
      'No achievements read model in this fixture.',
    );
  });

  it('keeps the unlock toast non-blocking and clears unseen notices only in session state', () => {
    vi.useFakeTimers();
    render(<Shell fixture={fixture} />);
    const toast = screen.getByTestId('achievement-toast');
    expect(toast.getAttribute('role')).toBe('status');
    expect(toast.getAttribute('aria-live')).toBe('polite');
    expect(toast.getAttribute('aria-modal')).toBeNull();
    expect(toast.textContent).toContain('Achievement unlocked');
    expect(toast.textContent).toContain('Team Lead');
    expect(toast.textContent).toContain('Time Traveller');
    expect(toast.textContent).not.toContain('First Light');
    expect(toast.contains(document.activeElement)).toBe(false);
    const storedBefore = localStorage.getItem(LAYOUT_STORAGE_KEY) ?? '';
    expect(storedBefore).not.toContain('achievement');
    expect(storedBefore).not.toContain('unseen');

    const taskDetailBefore = screen.getByTestId('task-detail').textContent;
    fireEvent.click(screen.getByTestId('achievement-toast-mark-seen'));
    expect(screen.getByTestId('task-detail').textContent).toBe(taskDetailBefore);
    expect(screen.queryByTestId('achievement-toast')).toBeNull();
    expect(screen.queryByTestId('profile-unseen-marker')).toBeNull();
    fireEvent.click(screen.getByTestId('profile-entry'));
    expect(screen.getByTestId('profile-menu-unseen').textContent).toContain(
      'Unseen achievements: 0',
    );
    fireEvent.click(screen.getByTestId('open-achievements'));
    expect((screen.getByTestId('achievements-mark-seen') as HTMLButtonElement).disabled).toBe(true);
    expect(localStorage.getItem(LAYOUT_STORAGE_KEY) ?? '').toBe(storedBefore);

    cleanup();
    render(<Shell fixture={fixture} />);
    expect(screen.getByTestId('profile-unseen-marker').textContent).toContain('2 unseen');
    expect(screen.getByTestId('achievement-toast').textContent).toContain('Team Lead');
    expect(localStorage.getItem(LAYOUT_STORAGE_KEY) ?? '').not.toContain('achievement');
  });

  it('hides the toast on its own, pauses on hover and focus, and keeps notices unseen', () => {
    vi.useFakeTimers();
    render(<Shell fixture={fixture} />);
    const advance = (ms: number) => act(() => void vi.advanceTimersByTime(ms));
    const toast = screen.getByTestId('achievement-toast');
    advance(3000);
    fireEvent.mouseEnter(toast);
    advance(60_000);
    fireEvent.focus(screen.getByTestId('achievement-toast-mark-seen'));
    fireEvent.mouseLeave(toast);
    advance(60_000);
    expect(toast.getAttribute('data-state')).toBe('shown');
    fireEvent.blur(screen.getByTestId('achievement-toast-mark-seen'));
    advance(3000);
    expect(toast.getAttribute('data-state')).toBe('leaving');
    advance(300);
    expect(screen.queryByTestId('achievement-toast')).toBeNull();
    expect(screen.getByTestId('profile-unseen-marker').textContent).toContain('2 unseen');
  });

  it('shows a hidden toast again when another goal unlocks', () => {
    vi.useFakeTimers();
    const page = parseAchievementPage(fixture.achievements);
    if (!page.ok) {
      throw new Error(page.label);
    }
    const toast = (value: typeof page.value) => (
      <AchievementToast page={value} unseenCount={value.unseen_count} onMarkSeen={() => {}} />
    );
    const { rerender } = render(toast(page.value));
    act(() => void vi.advanceTimersByTime(6000));
    act(() => void vi.advanceTimersByTime(300));
    expect(screen.queryByTestId('achievement-toast')).toBeNull();
    const [first] = achievementUnseenGoals(page.value);
    rerender(
      toast({
        ...page.value,
        goals: page.value.goals.filter((goal) => goal.slot !== first?.slot),
      }),
    );
    expect(screen.getByTestId('achievement-toast').getAttribute('data-state')).toBe('shown');
  });

  it('records shell owner interactions without changing task or approval state', () => {
    const { container } = render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('task-task-cache-question'));
    fireEvent.click(screen.getByTestId('scenario-coding'));
    expect(screen.getByTestId('pending-approval').textContent).toContain('approval-fixture-1');
    const pendingIdBefore = screen
      .getByTestId('pending-approval')
      .querySelector('.sb-task-id')?.textContent;
    const pendingSummary = screen.getByTestId('pending-approval').querySelector('p')?.textContent;
    const statusBefore = document.querySelector('.sb-conv-head .sb-pill')?.textContent;
    fireEvent.click(screen.getByTestId('approval-details-toggle'));
    expect(screen.getByTestId('approval-details').textContent).toContain('task-coding-ttl');
    expect(screen.getByTestId('pending-approval').querySelector('.sb-task-id')?.textContent).toBe(
      pendingIdBefore,
    );
    expect(screen.getByTestId('pending-approval').querySelector('p')?.textContent).toBe(
      pendingSummary,
    );
    expect(screen.getByTestId('pending-approval').textContent).toContain(
      'Reading a request never approves it.',
    );
    expect(document.querySelector('.sb-conv-head .sb-pill')?.textContent).toBe(statusBefore);
    fireEvent.click(screen.getByTestId('approval-details-toggle'));
    expect(screen.queryByTestId('approval-details')).toBeNull();
    fireEvent.click(screen.getByTestId('task-task-coding-ttl'));
    fireEvent.click(screen.getByTestId('scenario-question'));
    fireEvent.click(screen.getByTestId('view-office'));
    fireEvent.change(screen.getByTestId('office-replay-point'), { target: { value: '3' } });
    expect(screen.getByTestId('office-replay-status').textContent).toContain(
      'Replaying recorded point seq 3',
    );
    fireEvent.click(screen.getByTestId('scenario-eta'));
    fireEvent.click(screen.getByTestId('office-worker-lead:task-eta-deadline'));

    openAchievementsPage();
    const log = screen.getByTestId('owner-interactions');
    const rows = Array.from(log.querySelectorAll('li')).map((row) => row.textContent ?? '');
    expect(rows).toEqual([
      '#1 Inspect item Task task-cache-question',
      '#2 Open finished task details Task task-cache-question',
      '#3 Open approval details Approval approval-fixture-1',
      '#4 Inspect item Task task-coding-ttl',
      '#5 Replay activity stream From seq 3 to seq 4',
      '#6 Inspect item Task task-eta-deadline',
    ]);
    expect(log.textContent).not.toContain(hiddenReasoningMarker);
    expect(screen.getByTestId('owner-interactions').textContent).not.toContain('Tidepool');
    expect(authorityButtons(container)).toHaveLength(0);
  });

  it('keeps achievements profile-wide across scenarios, views, presets, palette and appearance', () => {
    const { container } = render(<Shell fixture={fixture} />);
    openAchievementsPage();
    const summary = screen.getByTestId('achievements-summary').textContent;
    fireEvent.click(screen.getByTestId('layout-preset-focus'));
    clickSetting('family-ion');
    clickSetting('appearance-light');
    fireEvent.click(screen.getByTestId('scenario-coding'));
    expect(screen.getByTestId('achievements-summary').textContent).toBe(summary);
    expect(screen.getByTestId('achievements-unseen').textContent).toContain(
      'Unseen achievements: 2',
    );
    expect(screen.getByTestId('profile-unseen-marker').textContent).toContain('2 unseen');
    const stored = JSON.parse(localStorage.getItem(LAYOUT_STORAGE_KEY) ?? '{}') as Record<
      string,
      unknown
    >;
    expect(Object.keys(stored)).not.toContain('achievements');
    expect(Object.keys(stored)).not.toContain('unseen');
    expect(JSON.stringify(stored)).not.toContain('owner-profile');

    fireEvent.click(screen.getByTestId('close-achievements'));
    fireEvent.click(screen.getByTestId('view-office'));
    const office = screen.getByTestId('task-view-office');
    expect(office.textContent).not.toContain('Achievement');
    expect(office.textContent).not.toContain('???');
    expect(office.textContent).not.toContain('First Light');
    expect(office.querySelector('[data-testid="achievements-page"]')).toBeNull();
    expect(screen.getByTestId('profile-unseen-marker').textContent).toContain('2 unseen');

    openAchievementsPage();
    fireEvent.click(screen.getByRole('button', { name: /Reset scenario/ }));
    expect(screen.queryByTestId('achievements-page')).toBeNull();
    expect(screen.getByTestId('view-conversation').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('profile-unseen-marker').textContent).toContain('2 unseen');
    expect(container.textContent).not.toContain(hiddenReasoningMarker);
  });
});

describe('achievements review regression coverage', () => {
  it('restores focus from the profile menu close button and closes the menu on Reset scenario', () => {
    render(<Shell fixture={fixture} />);
    fireEvent.click(screen.getByTestId('profile-entry'));
    expect(screen.getByTestId('profile-menu')).toBeTruthy();
    fireEvent.click(screen.getByTestId('close-profile-menu'));
    expect(screen.queryByTestId('profile-menu')).toBeNull();
    expect(document.activeElement).toBe(screen.getByTestId('profile-entry'));
    fireEvent.click(screen.getByTestId('profile-entry'));
    expect(screen.getByTestId('profile-menu')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /Reset scenario/ }));
    expect(screen.queryByTestId('profile-menu')).toBeNull();
  });

  it('renders all 17 unseen goals in the toast and positive bounded progress', () => {
    const page = structuredClone(fixture.achievements)!;
    page.unlocked_count = 17;
    page.unseen_count = 17;
    page.goals = ACHIEVEMENT_GOALS.map((definition, index) => ({
      slot: definition.slot,
      id: definition.id,
      name: definition.name,
      kind: definition.kind,
      unlocked: true,
      unlocked_at: 1_768_010_000 + index,
      progress:
        definition.slot === 'steady-hands'
          ? { current: 10, target: 10 }
          : definition.slot === 'four-desks'
            ? { current: 4, target: 4 }
            : null,
      notice_seq: index + 1,
    }));
    render(<Shell fixture={{ ...fixture, achievements: page } as unknown as ShellFixture} />);
    const toast = screen.getByTestId('achievement-toast');
    expect(toast.querySelectorAll('li')).toHaveLength(17);
    expect(screen.getByTestId('profile-unseen-marker').textContent).toContain('17 unseen');
    openAchievementsPage();
    expect(screen.getByTestId('achievement-progress-steady-hands').textContent).toBe(
      'Progress 10 of 10',
    );
    expect(screen.getByTestId('achievement-progress-four-desks').textContent).toBe(
      'Progress 4 of 4',
    );
    expect(screen.getByTestId('achievement-goal-steady-hands').textContent).toContain('Unlocked');
    expect(screen.getByTestId('achievement-goal-hidden_1').textContent).toContain('Unlocked');
  });
});
