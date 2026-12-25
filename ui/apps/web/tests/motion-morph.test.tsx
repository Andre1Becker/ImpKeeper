import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { EASINGS, MOTION_DURATIONS, Shell } from '@synapbench/design-system';
import { fixture } from '../src/fixtures';

interface MorphRectValues {
  left: number;
  top: number;
  width: number;
  height: number;
}

interface RecordedAnimation {
  element: Element;
  frames: unknown;
  options: unknown;
  cancelled: boolean;
  resolve: () => void;
  cancel: () => void;
}

const DEFAULT_BOARD_RECT: MorphRectValues = { left: 40, top: 200, width: 100, height: 12 };

const morphRects = new Map<string, MorphRectValues>([
  ['task-view-list', { left: 20, top: 100, width: 200, height: 24 }],
  ['task-view-board', { ...DEFAULT_BOARD_RECT }],
  ['task-view-timeline', { left: 10, top: 50, width: 50, height: 50 }],
  ['task-view-goals', { left: 30, top: 60, width: 80, height: 20 }],
]);

function resetMorphRects(): void {
  morphRects.clear();
  morphRects.set('task-view-list', { left: 20, top: 100, width: 200, height: 24 });
  morphRects.set('task-view-board', { ...DEFAULT_BOARD_RECT });
  morphRects.set('task-view-timeline', { left: 10, top: 50, width: 50, height: 50 });
  morphRects.set('task-view-goals', { left: 30, top: 60, width: 80, height: 20 });
}

function domRect(rect: MorphRectValues): DOMRect {
  return {
    ...rect,
    x: rect.left,
    y: rect.top,
    right: rect.left + rect.width,
    bottom: rect.top + rect.height,
    toJSON: () => ({ ...rect }),
  } as unknown as DOMRect;
}

const proto = HTMLElement.prototype as unknown as {
  getBoundingClientRect: () => DOMRect;
  animate?: unknown;
};
const originalGetBoundingClientRect = proto.getBoundingClientRect;
const originalAnimate = proto.animate;

function installRectStub(): void {
  proto.getBoundingClientRect = function (this: HTMLElement) {
    if (this.getAttribute('data-view-morph-anchor') !== null) {
      const view = this.closest('[data-testid^="task-view-"]');
      const key = view?.getAttribute('data-testid') ?? '';
      const rect = morphRects.get(key);
      if (rect) {
        return domRect(rect);
      }
    }
    return domRect({ left: 0, top: 0, width: 0, height: 0 });
  };
}

function installMorphStubs(): RecordedAnimation[] {
  const animations: RecordedAnimation[] = [];
  installRectStub();
  proto.animate = function (this: HTMLElement, frames: unknown, options: unknown) {
    let resolveFinished: (value: unknown) => void = () => undefined;
    let rejectFinished: (reason: unknown) => void = () => undefined;
    const finished = new Promise((resolve, reject) => {
      resolveFinished = resolve;
      rejectFinished = reject;
    });
    finished.catch(() => undefined);
    const record: RecordedAnimation = {
      element: this,
      frames,
      options,
      cancelled: false,
      resolve: () => resolveFinished(undefined),
      cancel: () => {
        record.cancelled = true;
        rejectFinished(new Error('cancelled'));
      },
    };
    animations.push(record);
    return {
      finished,
      cancel: () => record.cancel(),
      playState: 'running',
    } as unknown as Animation;
  };
  return animations;
}

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetMorphRects();
  proto.getBoundingClientRect = originalGetBoundingClientRect;
  if (originalAnimate === undefined) {
    delete proto.animate;
  } else {
    proto.animate = originalAnimate;
  }
});

describe('shared-element view morphing in jsdom', () => {
  it('morphs the shared selected-task anchor between anchored views under catalogue B', async () => {
    const animations = installMorphStubs();
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    expect(root.getAttribute('data-view-morph')).toBe('idle');
    expect(root.getAttribute('data-view-morph-reason')).toBeNull();

    // Conversation has no shared anchor: plain switch, no animation.
    fireEvent.click(screen.getByTestId('view-list'));
    expect(root.getAttribute('data-view-morph')).toBe('plain');
    expect(root.getAttribute('data-view-morph-reason')).toBe('no-shared-element');
    expect(animations.length).toBe(0);

    const listAnchors = document.querySelectorAll('[data-view-morph-anchor]');
    expect(listAnchors.length).toBe(1);
    expect(listAnchors.item(0)?.getAttribute('data-view-morph-anchor')).toBe('task-cache-question');

    // Presentation state prepared before the switch must survive it.
    fireEvent.click(screen.getByTestId('family-ion'));
    fireEvent.click(screen.getByTestId('appearance-light'));
    fireEvent.click(screen.getByTestId('layout-preset-focus'));
    fireEvent.click(screen.getByTestId('replay-probe-saved'));
    expect(screen.getByTestId('replay-success').textContent).toContain('3 events');
    const storedBefore = localStorage.getItem('synapbench.shell.layout.v1');
    const detailBefore = screen.getByTestId('task-detail').textContent;
    const themeBefore = {
      family: root.getAttribute('data-family'),
      resolved: root.getAttribute('data-resolved'),
      layout: root.getAttribute('data-layout'),
      motion: root.getAttribute('data-motion'),
      reduce: root.getAttribute('data-reduce-motion'),
    };

    fireEvent.click(screen.getByTestId('view-board'));
    // The incoming view renders immediately; the morph never delays the switch.
    expect(screen.getByTestId('task-view-board')).toBeTruthy();
    expect(root.getAttribute('data-view-morph')).toBe('morph');
    expect(root.getAttribute('data-view-morph-reason')).toBeNull();
    expect(animations.length).toBe(1);
    const record = animations[0]!;
    expect(record.frames).toEqual([
      {
        transform: 'translate(-20px, -100px) scale(2, 2)',
        transformOrigin: 'left top',
      },
      { transform: 'none', transformOrigin: 'left top' },
    ]);
    expect(record.options).toEqual({
      duration: MOTION_DURATIONS.spring,
      easing: EASINGS.spring,
      delay: 0,
      fill: 'none',
    });
    expect(record.cancelled).toBe(false);
    const boardAnchor = screen
      .getByTestId('task-view-board')
      .querySelector('[data-view-morph-anchor]');
    expect(boardAnchor?.getAttribute('data-view-morph-anchor')).toBe('task-cache-question');
    expect(boardAnchor?.getAttribute('data-morph-active')).toBe('true');
    expect(boardAnchor).toBe(record.element);

    // Presentation state only: the switched view changes, everything else persists.
    expect(localStorage.getItem('synapbench.shell.layout.v1')).toBe(storedBefore);
    expect(screen.getByTestId('task-detail').textContent).toBe(detailBefore);
    expect(screen.getByTestId('view-board').getAttribute('aria-pressed')).toBe('true');
    expect({
      family: root.getAttribute('data-family'),
      resolved: root.getAttribute('data-resolved'),
      layout: root.getAttribute('data-layout'),
      motion: root.getAttribute('data-motion'),
      reduce: root.getAttribute('data-reduce-motion'),
    }).toEqual(themeBefore);
    expect(screen.getByTestId('replay-success').textContent).toContain('3 events');
    expect(
      screen.queryByRole('button', { name: /^(approve|deny|pause|stop|steer|retry)$/i }),
    ).toBeNull();

    await act(async () => {
      record.resolve();
      await Promise.resolve();
    });
    expect(boardAnchor?.getAttribute('data-morph-active')).toBeNull();
    expect(root.getAttribute('data-view-morph')).toBe('morph');

    // Clicking the active view again never starts another animation.
    fireEvent.click(screen.getByTestId('view-board'));
    expect(animations.length).toBe(1);
    expect(root.getAttribute('data-view-morph')).toBe('morph');
  });

  it('keeps the morph off under catalogue A and reduced motion', () => {
    const animations = installMorphStubs();
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');

    fireEvent.click(screen.getByTestId('motion-calm'));
    fireEvent.click(screen.getByTestId('view-list'));
    expect(root.getAttribute('data-view-morph')).toBe('plain');
    expect(root.getAttribute('data-view-morph-reason')).toBe('calm-catalogue');
    fireEvent.click(screen.getByTestId('view-board'));
    expect(root.getAttribute('data-view-morph')).toBe('plain');
    expect(root.getAttribute('data-view-morph-reason')).toBe('calm-catalogue');
    expect(animations.length).toBe(0);

    // Reduced motion wins over the calm catalogue.
    fireEvent.click(screen.getByTestId('motion-expressive'));
    fireEvent.click(screen.getByTestId('reduce-motion-sim'));
    fireEvent.click(screen.getByTestId('view-timeline'));
    expect(root.getAttribute('data-view-morph')).toBe('plain');
    expect(root.getAttribute('data-view-morph-reason')).toBe('reduced-motion');
    expect(animations.length).toBe(0);

    fireEvent.click(screen.getByTestId('reduce-motion-sim'));
    fireEvent.click(screen.getByTestId('motion-calm'));
    fireEvent.click(screen.getByTestId('reduce-motion-sim'));
    fireEvent.click(screen.getByTestId('view-goals'));
    expect(root.getAttribute('data-view-morph')).toBe('plain');
    expect(root.getAttribute('data-view-morph-reason')).toBe('reduced-motion');
    expect(animations.length).toBe(0);
  });

  it('tags exactly one selected-task anchor in the six anchored views and none outside them, and fails closed without WAAPI', () => {
    // jsdom has no Element.prototype.animate: only the rectangle stub is installed.
    installRectStub();
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');
    const anchoredViews = ['list', 'board', 'timeline', 'graph', 'agents', 'goals'] as const;
    const unanchoredViews = [
      'conversation',
      'knowledge',
      'office',
      'vault',
      'extensions',
      'security',
      'analytics',
      'scheduler',
      'optimization',
    ] as const;

    expect(document.querySelectorAll('[data-view-morph-anchor]').length).toBe(0);
    // The goal scenario records agent assignments, so the Agents view renders task rows.
    fireEvent.click(screen.getByTestId('scenario-goal'));
    fireEvent.click(screen.getByTestId('view-list'));
    expect(root.getAttribute('data-view-morph')).toBe('plain');
    expect(root.getAttribute('data-view-morph-reason')).toBe('no-shared-element');

    for (const view of anchoredViews) {
      if (view !== 'list') {
        fireEvent.click(screen.getByTestId(`view-${view}`));
        // The anchor exists in both views; with the missing WAAPI (or, for graph/agents/goals,
        // an unmapped zero-size rectangle) the switch records plain/no-shared-element.
        expect(root.getAttribute('data-view-morph')).toBe('plain');
        expect(root.getAttribute('data-view-morph-reason')).toBe('no-shared-element');
      }
      const panel = screen.getByTestId(`task-view-${view}`);
      const anchors = panel.querySelectorAll('[data-view-morph-anchor]');
      expect(anchors.length).toBe(1);
      expect(anchors.item(0)?.getAttribute('data-view-morph-anchor')).toBe('task-goal-build');
      expect((anchors.item(0) as HTMLElement).className).toBe('sb-task-title');
      expect(document.querySelectorAll('[data-morph-active]').length).toBe(0);
    }

    const unanchoredPanels: Record<(typeof unanchoredViews)[number], string | null> = {
      conversation: null,
      knowledge: 'knowledge-view',
      office: 'task-view-office',
      vault: 'vault-view',
      extensions: 'extension-view',
      security: 'security-view',
      analytics: 'analytics-view',
      scheduler: 'scheduler-view',
      optimization: 'optimization-view',
    };
    for (const view of unanchoredViews) {
      fireEvent.click(screen.getByTestId(`view-${view}`));
      expect(root.getAttribute('data-view-morph')).toBe('plain');
      expect(root.getAttribute('data-view-morph-reason')).toBe('no-shared-element');
      const panelTestId = unanchoredPanels[view];
      if (panelTestId === null) {
        expect(screen.queryByTestId('task-view-conversation')).toBeNull();
      } else {
        expect(
          screen.getByTestId(panelTestId).querySelectorAll('[data-view-morph-anchor]').length,
        ).toBe(0);
      }
      expect(document.querySelectorAll('[data-view-morph-anchor]').length).toBe(0);
    }
  });

  it('skips unanchored views, zero-size anchors and resets the morph status to idle', () => {
    const animations = installMorphStubs();
    render(<Shell fixture={fixture} />);
    const root = screen.getByTestId('shell-root');

    fireEvent.click(screen.getByTestId('view-list'));
    fireEvent.click(screen.getByTestId('view-board'));
    expect(root.getAttribute('data-view-morph')).toBe('morph');
    expect(animations.length).toBe(1);
    expect(animations[0]!.cancelled).toBe(false);
    expect(
      screen.getByTestId('task-view-board').querySelector('[data-morph-active]'),
    ).not.toBeNull();

    // Unanchored target: cancel the running animation; no shared element exists.
    fireEvent.click(screen.getByTestId('view-knowledge'));
    expect(root.getAttribute('data-view-morph')).toBe('plain');
    expect(root.getAttribute('data-view-morph-reason')).toBe('no-shared-element');
    expect(animations.length).toBe(1);
    expect(animations[0]!.cancelled).toBe(true);
    expect(document.querySelector('[data-morph-active]')).toBeNull();

    // A zero-size shared anchor fails closed into plain/no-shared-element.
    fireEvent.click(screen.getByTestId('view-list'));
    morphRects.delete('task-view-board');
    fireEvent.click(screen.getByTestId('view-board'));
    expect(root.getAttribute('data-view-morph')).toBe('plain');
    expect(root.getAttribute('data-view-morph-reason')).toBe('no-shared-element');
    expect(animations.length).toBe(1);

    // Scenario change resets the status to idle without an animation.
    morphRects.set('task-view-board', { ...DEFAULT_BOARD_RECT });
    fireEvent.click(screen.getByTestId('scenario-goal'));
    expect(root.getAttribute('data-view-morph')).toBe('idle');
    expect(root.getAttribute('data-view-morph-reason')).toBeNull();
    expect(animations.length).toBe(1);

    // Anchored switch on the goal scenario morphs; Reset scenario cancels it and clears to idle.
    fireEvent.click(screen.getByTestId('view-list'));
    expect(animations.length).toBe(2);
    fireEvent.click(screen.getByTestId('view-goals'));
    expect(root.getAttribute('data-view-morph')).toBe('morph');
    expect(animations.length).toBe(3);
    // The new switch supersedes (cancels) the still-running list animation.
    expect(animations[1]!.cancelled).toBe(true);
    expect(animations[2]!.cancelled).toBe(false);
    expect(
      screen.getByTestId('task-view-goals').querySelector('[data-morph-active]'),
    ).not.toBeNull();
    fireEvent.click(screen.getByText('Reset scenario'));
    expect(root.getAttribute('data-view-morph')).toBe('idle');
    expect(root.getAttribute('data-view-morph-reason')).toBeNull();
    expect(screen.getByTestId('view-conversation').getAttribute('aria-pressed')).toBe('true');
    expect(animations[2]!.cancelled).toBe(true);
    expect(document.querySelector('[data-morph-active]')).toBeNull();
    expect(animations.length).toBe(3);

    // Reset layout state through the command palette clears to idle without an animation.
    fireEvent.click(screen.getByTestId('view-list'));
    fireEvent.click(screen.getByTestId('view-board'));
    expect(animations.length).toBe(4);
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const dialog = screen.getByRole('dialog', { name: 'Command palette' });
    const input = within(dialog).getByLabelText('Filter commands');
    fireEvent.change(input, { target: { value: 'Reset layout' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(root.getAttribute('data-view-morph')).toBe('idle');
    expect(root.getAttribute('data-view-morph-reason')).toBeNull();
    expect(animations[3]!.cancelled).toBe(true);
    expect(document.querySelector('[data-morph-active]')).toBeNull();
    expect(animations.length).toBe(4);

    // The Reset layout keyboard shortcut takes the same reset path.
    fireEvent.click(screen.getByTestId('view-list'));
    expect(animations.length).toBe(5);
    fireEvent.click(screen.getByTestId('view-board'));
    expect(animations.length).toBe(6);
    expect(root.getAttribute('data-view-morph')).toBe('morph');
    fireEvent.keyDown(window, { key: 'l', ctrlKey: true, shiftKey: true });
    expect(root.getAttribute('data-view-morph')).toBe('idle');
    expect(root.getAttribute('data-view-morph-reason')).toBeNull();
    expect(animations[5]!.cancelled).toBe(true);
    expect(document.querySelector('[data-morph-active]')).toBeNull();
    expect(animations.length).toBe(6);
  });
});
