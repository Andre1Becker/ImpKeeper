import { expect, test } from 'playwright/test';
import AxeBuilder from '@axe-core/playwright';
import { clickSetting } from './settings';

const BASE_URL = 'http://127.0.0.1:4173';
const HIDDEN_MARKER = 'hidden-reasoning-marker-must-not-render';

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
  for (let index = 0; index < 250; index += 1) {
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

const AUTHORITY_BUTTON_NAME =
  /^(approve|deny|pause|stop|cancel|resume|steer|retry|reorder|reassign|inspect|follow|replay)\b/i;
const OFFICE_VIEW_ONLY_CONTROLS: Record<string, { testId: string; labels: string[] }> = {
  motion: { testId: 'office-motion-toggle', labels: ['Pause motion', 'Resume motion'] },
  'jump-live': { testId: 'office-jump-live', labels: ['Jump to live'] },
};

async function countAuthorityButtons(page: import('playwright/test').Page): Promise<number> {
  const candidates = page.getByRole('button', { name: AUTHORITY_BUTTON_NAME });
  const count = await candidates.count();
  let exempt = 0;
  for (let index = 0; index < count; index += 1) {
    const exempted = await candidates.nth(index).evaluate((element, controls) => {
      const control = element.getAttribute('data-office-control');
      if (control === null || !Object.prototype.hasOwnProperty.call(controls, control)) {
        return false;
      }
      const allowed = controls[control]!;
      const normalise = (value: string | null): string => (value ?? '').replace(/\s+/g, ' ').trim();
      let name = normalise(element.getAttribute('aria-label'));
      if (name.length === 0) {
        name = normalise(
          element.tagName === 'INPUT' ? element.getAttribute('value') : element.textContent,
        );
      }
      return (
        name.length > 0 &&
        element.getAttribute('data-testid') === allowed.testId &&
        allowed.labels.includes(name)
      );
    }, OFFICE_VIEW_ONLY_CONTROLS);
    if (exempted) {
      exempt += 1;
    }
  }
  return count - exempt;
}

async function openAchievements(page: import('playwright/test').Page): Promise<void> {
  await page.getByTestId('profile-entry').click();
  await expect(page.getByTestId('profile-menu')).toBeVisible();
  await page.getByTestId('open-achievements').click();
  await expect(page.getByTestId('achievements-page')).toBeVisible();
}

test('achievements page renders profile summary, visible goals, hidden masks and bounded progress read-only', async ({
  page,
}) => {
  test.setTimeout(90_000);
  const entry = page.getByTestId('profile-entry');
  await expect(entry).toHaveAttribute('aria-expanded', 'false');
  await expect(page.getByTestId('profile-unseen-marker')).toContainText('2 unseen');
  await entry.click();
  await expect(entry).toHaveAttribute('aria-expanded', 'true');
  await expect(page.getByTestId('profile-menu')).toBeVisible();
  await expect(page.getByTestId('profile-summary')).toHaveText('3 of 17 unlocked');
  await expect(page.getByTestId('profile-menu-unseen')).toContainText('Unseen achievements: 2');
  await page.getByTestId('close-profile-menu').click();
  await expect(page.getByTestId('profile-menu')).toBeHidden();
  await expect(entry).toBeFocused();
  await entry.click();
  await expect(page.getByTestId('profile-menu')).toBeVisible();
  await page.getByTestId('open-achievements').click();
  await expect(page.getByTestId('profile-menu')).toBeHidden();
  await expect(page.getByTestId('achievements-heading')).toBeFocused();
  await expect(page.getByTestId('achievements-summary')).toContainText('3 of 17 unlocked');
  await expect(page.getByTestId('achievements-unseen')).toContainText('Unseen achievements: 2');
  await expect(page.getByTestId('achievement-goals').locator('li')).toHaveCount(17);

  await expect(page.getByTestId('achievement-goal-first-light')).toContainText('Unlocked');
  await expect(page.getByTestId('achievement-unlocked-at-first-light')).toHaveText(
    /^Unlocked at 2026-01-10 \d{2}:\d{2} UTC$/,
  );
  await expect(page.getByTestId('achievement-progress-steady-hands')).toHaveText(
    'Progress 3 of 10',
  );
  await expect(page.getByTestId('achievement-progress-four-desks')).toHaveText('Progress 2 of 4');
  await expect(page.getByTestId('achievement-progress-first-light')).toHaveCount(0);
  for (let index = 1; index <= 5; index += 1) {
    const masked = page.getByTestId(`achievement-goal-hidden_${index}`);
    await expect(masked).toContainText('???');
    await expect(masked).toContainText('Locked');
    await expect(masked).not.toContainText('Hidden');
  }
  const text = await page.evaluate(() => document.body.innerText);
  const html = await page.content();
  for (const hiddenLeak of [
    'Night Shift',
    'night-shift',
    'Curious Colleague',
    'curious-colleague',
    'Fine Print',
    'fine-print',
    'Red Button',
    'red-button',
    'Clean Recovery',
    'clean-recovery',
  ]) {
    expect(text).not.toContain(hiddenLeak);
    expect(html).not.toContain(hiddenLeak);
  }
  await expect(page.getByTestId('achievement-goal-hidden_6')).toContainText('Time Traveller');
  await expect(page.getByTestId('achievement-goal-hidden_6')).toContainText('Unlocked');
  await expect(page.getByTestId('achievement-goal-hidden_6')).not.toContainText('???');
  expect(await countAuthorityButtons(page)).toBe(0);
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByTestId('close-achievements').click();
  await expect(page.getByTestId('achievements-page')).toHaveCount(0);
  await expect(page.getByTestId('profile-entry')).toBeFocused();
});

test('achievements support keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  expect(await tabToTestId(page, 'profile-entry')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('profile-menu')).toBeVisible();
  expect(await tabToTestId(page, 'open-achievements')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('achievements-page')).toBeVisible();
  await expect(page.getByTestId('achievements-heading')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(page.getByTestId('close-achievements')).toBeFocused();
  const closeOutline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(closeOutline.style).toBe('solid');
  expect(closeOutline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('achievements-page')).toHaveCount(0);
  await expect(page.getByTestId('profile-entry')).toBeFocused();
  await page.getByTestId('profile-entry').click();
  await page.getByTestId('open-achievements').click();
  await expect(page.getByTestId('achievements-heading')).toBeFocused();

  const states = page.locator('.sb-achievement-state');
  expect(await states.count()).toBe(17);
  for (let index = 0; index < (await states.count()); index += 1) {
    await expect(states.nth(index).locator('.ph')).toHaveCount(1);
    await expect(states.nth(index).locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(states.nth(index)).not.toBeEmpty();
  }
  const marker = page.getByTestId('profile-unseen-marker');
  await expect(marker.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(marker).not.toBeEmpty();

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await openAchievements(page);
  await settle(page);
  const metrics = await page.evaluate(() => ({
    horizontalOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    verticalOverflow: document.documentElement.scrollHeight - document.documentElement.clientHeight,
  }));
  expect(metrics.horizontalOverflow).toBeLessThanOrEqual(1);
  expect(metrics.verticalOverflow).toBeLessThanOrEqual(1);
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);
});

test('achievements page passes automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      await page.getByTestId('profile-entry').click();
      await expect(page.getByTestId('profile-menu')).toBeVisible();
      const menuAxe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(menuAxe.violations, `${family}/${appearance} profile menu`).toEqual([]);
      await page.getByTestId('open-achievements').click();
      await settle(page);
      await expect(page.getByTestId('achievements-page')).toBeVisible();
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} achievements page`).toEqual([]);
      await page.getByTestId('close-achievements').click();
    }
  }
});

test('achievements unlock toast and notices stay read-only and session-only', async ({ page }) => {
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  const toast = page.getByTestId('achievement-toast');
  await expect(toast).toBeVisible();
  await expect(toast).toHaveAttribute('role', 'status');
  await expect(toast).toHaveAttribute('aria-live', 'polite');
  await expect(toast).not.toHaveAttribute('aria-modal', 'true');
  await expect(toast).toContainText('Achievement unlocked');
  await expect(toast).toContainText('Team Lead');
  await expect(toast).toContainText('Time Traveller');
  await expect(toast).not.toContainText('First Light');
  const taskDetailBefore = await page.getByTestId('task-detail').innerText();
  const storedBefore = await page.evaluate(
    () => localStorage.getItem('impkeeper.shell.layout.v1') ?? '',
  );
  expect(storedBefore).not.toContain('achievement');
  expect(storedBefore).not.toContain('unseen');

  await page.getByTestId('achievement-toast-mark-seen').click();
  expect(await page.getByTestId('task-detail').innerText()).toBe(taskDetailBefore);
  await expect(page.getByTestId('achievement-toast')).toHaveCount(0);
  await expect(page.getByTestId('profile-unseen-marker')).toHaveCount(0);
  await page.getByTestId('profile-entry').click();
  await expect(page.getByTestId('profile-menu-unseen')).toContainText('Unseen achievements: 0');
  await page.getByTestId('open-achievements').click();
  await expect(page.getByTestId('achievements-mark-seen')).toBeDisabled();
  await expect(page.getByTestId('achievements-unseen')).toContainText('Unseen achievements: 0');
  const storedAfter = await page.evaluate(
    () => localStorage.getItem('impkeeper.shell.layout.v1') ?? '',
  );
  expect(storedAfter).toBe(storedBefore);

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await expect(page.getByTestId('profile-unseen-marker')).toContainText('2 unseen');
  await expect(page.getByTestId('achievement-toast')).toContainText('Team Lead');
  await expect(page.getByTestId('achievement-toast')).toHaveCount(0, { timeout: 10_000 });
  await expect(page.getByTestId('profile-unseen-marker')).toContainText('2 unseen');
});

test('achievements stay profile-wide across layout presets, scenarios and palette choices', async ({
  page,
}) => {
  await openAchievements(page);
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('achievements-page')).toBeVisible();
    await expect(page.getByTestId('achievements-summary')).toContainText('3 of 17 unlocked');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('achievements-page')).toBeVisible();
  await expect(page.getByTestId('achievements-unseen')).toContainText('Unseen achievements: 2');
  await clickSetting(page, 'family-ion');
  await clickSetting(page, 'appearance-light');
  await expect(page.getByTestId('achievements-summary')).toContainText('3 of 17 unlocked');
  await expect(page.getByTestId('profile-unseen-marker')).toContainText('2 unseen');
  const stored = await page.evaluate(() => localStorage.getItem('impkeeper.shell.layout.v1') ?? '');
  expect(stored).not.toContain('achievement');
  expect(stored).not.toContain('unseen');
  expect(stored).not.toContain('owner-profile');

  await page.getByTestId('close-achievements').click();
  await page.getByTestId('view-office').click();
  const officeText = await page.getByTestId('task-view-office').innerText();
  expect(officeText).not.toContain('Achievement');
  expect(officeText).not.toContain('???');
  expect(officeText).not.toContain('First Light');
  await expect(page.getByTestId('achievements-page')).toHaveCount(0);

  await openAchievements(page);
  await page.getByRole('button', { name: /Reset scenario/ }).click();
  await expect(page.getByTestId('achievements-page')).toHaveCount(0);
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('profile-unseen-marker')).toContainText('2 unseen');
});
