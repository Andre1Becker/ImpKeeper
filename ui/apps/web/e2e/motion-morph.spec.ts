import { expect, test } from 'playwright/test';
import AxeBuilder from '@axe-core/playwright';
import { clickSetting } from './settings';

const BASE_URL = 'http://127.0.0.1:4173';

interface RecordedMorph {
  duration: number;
  delay: number;
  easing: string;
  fill: string;
  frames: { transform: string; transformOrigin: string }[];
}

interface MorphActiveState {
  seen: number;
  cleared: boolean;
}

let externalRequests: string[] = [];
let pageErrors: string[] = [];
let consoleErrors: string[] = [];

test.beforeEach(async ({ page }) => {
  externalRequests = [];
  pageErrors = [];
  consoleErrors = [];
  page.on('request', (request) => {
    const url = request.url();
    if (!url.startsWith(BASE_URL) && !url.startsWith('data:')) {
      externalRequests.push(url);
    }
  });
  page.on('pageerror', (error) => pageErrors.push(error.message));
  page.on('console', (message) => {
    if (message.type() === 'error') {
      consoleErrors.push(message.text());
    }
  });
  await page.goto('/');
  await expect(page.getByTestId('shell-root')).toBeVisible();
});

test.afterEach(() => {
  expect(externalRequests, 'external network requests').toEqual([]);
  expect(pageErrors, 'page errors').toEqual([]);
  expect(consoleErrors, 'console errors').toEqual([]);
});

async function tabToTestId(page: import('playwright/test').Page, testid: string): Promise<boolean> {
  for (let index = 0; index < 200; index += 1) {
    await page.keyboard.press('Tab');
    const found = await page.evaluate(
      (id) => document.activeElement?.getAttribute('data-testid') === id,
      testid,
    );
    if (found) {
      return true;
    }
  }
  return false;
}

async function settle(page: import('playwright/test').Page): Promise<void> {
  await page.evaluate(async () => {
    const animations = document.getAnimations?.() ?? [];
    await Promise.all(
      animations.map((animation) =>
        Promise.race([
          animation.finished.catch(() => undefined),
          new Promise<void>((resolve) => {
            setTimeout(resolve, 500);
          }),
        ]),
      ),
    );
    await new Promise<void>((resolve) => {
      requestAnimationFrame(() => {
        requestAnimationFrame(() => resolve());
      });
    });
  });
}

async function hookMorphAnimations(page: import('playwright/test').Page): Promise<void> {
  await page.evaluate(() => {
    const host = window as unknown as {
      __morphAnimations: RecordedMorph[];
      __morphActive: MorphActiveState;
      __morphObserver?: MutationObserver;
    };
    host.__morphAnimations = [];
    host.__morphActive = { seen: 0, cleared: false };
    const observer = new MutationObserver((records) => {
      for (const record of records) {
        if (record.attributeName !== 'data-morph-active') {
          continue;
        }
        const value = (record.target as HTMLElement).getAttribute('data-morph-active');
        if (value === 'true') {
          host.__morphActive.seen += 1;
        } else {
          host.__morphActive.cleared = true;
        }
      }
    });
    observer.observe(document.body, {
      subtree: true,
      attributes: true,
      attributeFilter: ['data-morph-active'],
    });
    host.__morphObserver = observer;
    const proto = HTMLElement.prototype as unknown as {
      animate: (this: HTMLElement, frames: unknown, options: unknown) => unknown;
    };
    const original = proto.animate;
    proto.animate = function (this: HTMLElement, frames: unknown, options: unknown) {
      const opts = (typeof options === 'number' ? { duration: options } : (options ?? {})) as {
        duration?: number;
        delay?: number;
        easing?: string;
        fill?: string;
      };
      const list = Array.isArray(frames)
        ? frames.map((frame) => ({
            transform: String((frame as { transform?: string }).transform ?? ''),
            transformOrigin: String((frame as { transformOrigin?: string }).transformOrigin ?? ''),
          }))
        : [];
      host.__morphAnimations.push({
        duration: Number(opts.duration ?? 0),
        delay: Number(opts.delay ?? 0),
        easing: String(opts.easing ?? ''),
        fill: String(opts.fill ?? ''),
        frames: list,
      });
      return original.apply(this, [frames, options]);
    };
  });
}

async function recordedMorphs(page: import('playwright/test').Page): Promise<RecordedMorph[]> {
  return page.evaluate(
    () => (window as unknown as { __morphAnimations: RecordedMorph[] }).__morphAnimations,
  );
}

async function morphActiveState(page: import('playwright/test').Page): Promise<MorphActiveState> {
  return page.evaluate(
    () => (window as unknown as { __morphActive: MorphActiveState }).__morphActive,
  );
}

test('shared-element morphing runs between anchored views under catalogue B', async ({ page }) => {
  test.setTimeout(90_000);
  await hookMorphAnimations(page);
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-view-morph', 'idle');
  const storedBefore = await page.evaluate(
    () => localStorage.getItem('impkeeper.shell.layout.v1') ?? '',
  );

  // Conversation has no shared anchor: plain switch, no animation.
  await page.getByTestId('view-list').click();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-view-morph', 'plain');
  await expect(page.getByTestId('shell-root')).toHaveAttribute(
    'data-view-morph-reason',
    'no-shared-element',
  );
  expect((await recordedMorphs(page)).length).toBe(0);
  await expect(page.locator('[data-view-morph-anchor]')).toHaveCount(1);
  await expect(page.locator('[data-view-morph-anchor="task-coding-ttl"]')).toHaveCount(1);

  await page.getByTestId('view-board').click();
  // The incoming view renders immediately; the morph never blocks the switch.
  await expect(page.getByTestId('task-view-board')).toBeVisible();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-view-morph', 'morph');
  await expect(page.getByTestId('shell-root')).not.toHaveAttribute('data-view-morph-reason', /.*/);
  const morphs = await recordedMorphs(page);
  expect(morphs.length).toBe(1);
  const morph = morphs[0]!;
  expect(morph.duration).toBe(420);
  expect(morph.delay).toBe(0);
  expect(morph.fill).toBe('none');
  expect(morph.easing.startsWith('linear(')).toBe(true);
  expect(morph.frames.length).toBe(2);
  expect(morph.frames[0]!.transform).toMatch(/^translate\(-?[\d.]+px, -?[\d.]+px\) scale\(/);
  expect(morph.frames[0]!.transformOrigin).toBe('left top');
  expect(morph.frames[1]!.transform).toBe('none');
  expect(morph.frames[1]!.transformOrigin).toBe('left top');
  await expect.poll(async () => (await morphActiveState(page)).seen).toBeGreaterThan(0);
  await settle(page);
  await expect(page.locator('[data-morph-active="true"]')).toHaveCount(0);
  await expect.poll(async () => (await morphActiveState(page)).cleared).toBe(true);
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-view-morph', 'morph');

  // Presentation state only: selection, approval, layout and read-only boundary persist.
  await expect(page.getByTestId('task-detail')).toContainText('Shorten cache lifetime');
  await expect(page.getByTestId('pending-approval')).toContainText('Fixture request');
  expect(await page.evaluate(() => localStorage.getItem('impkeeper.shell.layout.v1') ?? '')).toBe(
    storedBefore,
  );
  const authority = page.getByRole('button', {
    name: /^(approve|deny|pause|stop|cancel|resume|steer|retry|reorder|reassign|inspect|follow)\b/i,
  });
  await expect(authority).toHaveCount(0);

  // Keyboard view switching leaves the morph available and keeps visible focus.
  expect(await tabToTestId(page, 'view-timeline')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-timeline')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('task-view-timeline')).toBeVisible();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-view-morph', 'morph');
  expect((await recordedMorphs(page)).length).toBe(2);
  await settle(page);
});

test('shared-element morphing stays off under the calm catalogue and reduced motion', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await hookMorphAnimations(page);

  await clickSetting(page, 'motion-calm');
  await page.getByTestId('view-list').click();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-view-morph', 'plain');
  await expect(page.getByTestId('shell-root')).toHaveAttribute(
    'data-view-morph-reason',
    'calm-catalogue',
  );
  await page.getByTestId('view-board').click();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-view-morph', 'plain');
  await expect(page.getByTestId('shell-root')).toHaveAttribute(
    'data-view-morph-reason',
    'calm-catalogue',
  );
  expect((await recordedMorphs(page)).length).toBe(0);
  await expect(page.locator('[data-morph-active="true"]')).toHaveCount(0);

  await clickSetting(page, 'motion-expressive');
  await clickSetting(page, 'reduce-motion-sim');
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  await page.getByTestId('view-timeline').click();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-view-morph', 'plain');
  await expect(page.getByTestId('shell-root')).toHaveAttribute(
    'data-view-morph-reason',
    'reduced-motion',
  );
  expect((await recordedMorphs(page)).length).toBe(0);
  await expect(page.locator('[data-morph-active="true"]')).toHaveCount(0);

  await clickSetting(page, 'reduce-motion-sim');
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'false');
  await page.getByTestId('view-goals').click();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-view-morph', 'morph');
  expect((await recordedMorphs(page)).length).toBe(1);
  await settle(page);
});

test('shared-element morphing skips unanchored views, resets to idle and passes accessibility', async ({
  page,
}) => {
  test.setTimeout(300_000);
  await hookMorphAnimations(page);
  const root = page.getByTestId('shell-root');

  await page.getByTestId('view-list').click();
  await page.getByTestId('view-board').click();
  await expect(root).toHaveAttribute('data-view-morph', 'morph');
  expect((await recordedMorphs(page)).length).toBe(1);
  await settle(page);

  await page.getByTestId('view-knowledge').click();
  await expect(root).toHaveAttribute('data-view-morph', 'plain');
  await expect(root).toHaveAttribute('data-view-morph-reason', 'no-shared-element');
  await page.getByTestId('view-office').click();
  await expect(root).toHaveAttribute('data-view-morph', 'plain');
  await expect(root).toHaveAttribute('data-view-morph-reason', 'no-shared-element');
  await page.getByTestId('view-conversation').click();
  await expect(root).toHaveAttribute('data-view-morph', 'plain');
  await expect(root).toHaveAttribute('data-view-morph-reason', 'no-shared-element');
  expect((await recordedMorphs(page)).length).toBe(1);
  await expect(page.locator('[data-morph-active="true"]')).toHaveCount(0);

  // Scenario change resets to idle without an animation.
  await page.getByTestId('scenario-goal').click();
  await expect(root).toHaveAttribute('data-view-morph', 'idle');
  await expect(root).not.toHaveAttribute('data-view-morph-reason', /.*/);
  expect((await recordedMorphs(page)).length).toBe(1);

  // Reset scenario returns to conversation and idle.
  await page.getByTestId('view-list').click();
  await page.getByTestId('view-goals').click();
  await expect(root).toHaveAttribute('data-view-morph', 'morph');
  await page.getByRole('button', { name: 'Reset scenario' }).click();
  await expect(root).toHaveAttribute('data-view-morph', 'idle');
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');

  // Restore layout defaults via the palette clears to idle without an animation.
  await page.getByTestId('view-list').click();
  await page.getByTestId('view-board').click();
  const beforeResetLayout = (await recordedMorphs(page)).length;
  await page.keyboard.press('Control+k');
  const dialog = page.getByRole('dialog', { name: 'Command palette' });
  await dialog.getByLabel('Filter commands').fill('Restore layout defaults');
  await page.keyboard.press('Enter');
  await expect(dialog).toHaveCount(0);
  await expect(root).toHaveAttribute('data-view-morph', 'idle');
  expect((await recordedMorphs(page)).length).toBe(beforeResetLayout);
  await settle(page);

  // Per-theme automated accessibility after a morphed view switch.
  await page.getByTestId('view-list').click();
  await page.getByTestId('view-board').click();
  await settle(page);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(root).toHaveAttribute('data-family', family);
      await expect(root).toHaveAttribute('data-resolved', appearance);
      await expect(page.getByTestId('view-board')).toHaveAttribute('aria-pressed', 'true');
      await settle(page);
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} morphed board view`).toEqual([]);
    }
  }

  // 200 % zoom (640 x 450 CSS px) without overflow and with zero axe violations.
  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(root).toBeVisible();
  await page.getByTestId('view-list').click();
  await page.getByTestId('view-board').click();
  await settle(page);
  const metrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(metrics.horizontalOverflow, 'morph horizontal overflow').toBeLessThanOrEqual(1);
  expect(metrics.verticalOverflow, 'morph vertical overflow').toBeLessThanOrEqual(1);
  const zoomAxe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(zoomAxe.violations, 'morph axe at 200 percent zoom').toEqual([]);
});
