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

test('knowledge view renders index status, layers, flags, preferences and exclusions read-only', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-knowledge')).toHaveAttribute('aria-pressed', 'false');
  await page.getByTestId('view-knowledge').click();
  await expect(page.getByTestId('view-knowledge')).toHaveAttribute('aria-pressed', 'true');
  const view = page.getByTestId('knowledge-view');
  await expect(view).toBeVisible();
  await expect(page.getByTestId('thread')).toHaveCount(0);
  await expect(view.locator('button')).toHaveCount(0);

  await expect(page.getByTestId('knowledge-freshness')).toContainText('Stale');
  await expect(page.getByTestId('knowledge-freshness')).toHaveAttribute('data-freshness', 'stale');
  await expect(page.getByTestId('knowledge-checked')).toHaveText(/^Checked at \d{2}:\d{2} UTC$/);
  await expect(page.getByTestId('knowledge-active-scope')).toHaveText(
    'Active scope: main · default',
  );
  await expect(page.getByTestId('knowledge-scope-1')).toContainText(
    'entries 14 · files 9 · symbols 5 · exclusions 4',
  );

  const layerOrder = await page
    .locator('[data-testid^="knowledge-layer-"]')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(layerOrder).toEqual([
    'knowledge-layer-global_memory',
    'knowledge-layer-project_knowledge',
    'knowledge-layer-retained_task_state',
    'knowledge-layer-temporary_session_context',
    'knowledge-layer-agent_assignment_context',
    'knowledge-layer-retained_artifact',
  ]);
  await expect(page.getByTestId('knowledge-layer-agent_assignment_context')).toContainText(
    'No entries.',
  );
  await expect(page.getByTestId('knowledge-entry-flags-kn-cache-lifetime')).toContainText(
    'Conflict',
  );
  await expect(page.getByTestId('knowledge-entry-flags-kn-deploy-procedure')).toContainText(
    'Weak provenance',
  );
  await expect(page.getByTestId('knowledge-entry-kn-global-misplaced')).toContainText(
    'Quarantined · not retrievable',
  );
  await expect(page.getByTestId('knowledge-entry-kn-env-secret')).toContainText(
    'Sensitivity: Sensitive',
  );
  await expect(page.getByTestId('knowledge-deletion-kn-build-convention')).toContainText(
    'Deletion requires explicit owner authorization',
  );
  await expect(page.getByTestId('knowledge-deletion-kn-env-secret')).toContainText(
    'Derived entry · deletion does not require explicit owner authorization',
  );

  await expect(page.getByTestId('knowledge-preferences')).toContainText(
    'Pending preference approvals (1)',
  );
  await expect(page.getByTestId('knowledge-preference-pref-cache-utc')).toContainText(
    'Prefer tide readings in UTC in summaries.',
  );
  const choices = await page
    .getByTestId('knowledge-choices-pref-cache-utc')
    .locator('li')
    .evaluateAll((nodes) => nodes.map((node) => node.textContent?.trim() ?? ''));
  expect(choices).toEqual(['Save globally', 'Save for this project', 'Ignore (default)']);
  await expect(page.getByTestId('knowledge-preferences')).toContainText(
    'Reading a preference request never approves it.',
  );
  await expect(page.getByTestId('knowledge-preferences')).toContainText(
    'Global promotion requires an explicit approval token.',
  );

  const exclusions = await page
    .getByTestId('knowledge-exclusions')
    .locator('li')
    .evaluateAll((nodes) => nodes.map((node) => node.textContent?.trim() ?? ''));
  expect(exclusions).toEqual([
    '.env · Reason: Sensitive',
    'dist/ · Reason: Generated',
    'node_modules/ · Reason: Dependency',
    'secrets/local.pem · Reason: Sensitive',
  ]);
  await expect(page.getByTestId('knowledge-readonly-note')).toContainText('Read-only');
  await expect(
    page.getByRole('button', {
      name: /^(approve|deny|ignore|promote|delete|pause|stop|cancel|steer|retry|reorder|reassign)\b/i,
    }),
  ).toHaveCount(0);
  for (const forbidden of [
    'Save globally',
    'Save for this project',
    'Ignore',
    'Delete entry',
    'Approve promotion',
  ]) {
    await expect(page.getByRole('button', { name: forbidden, exact: true })).toHaveCount(0);
  }
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('knowledge view supports keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  expect(await tabToTestId(page, 'view-knowledge')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-knowledge')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('knowledge-view')).toBeVisible();

  const freshness = page.getByTestId('knowledge-freshness');
  await expect(freshness.locator('.ph')).toHaveCount(1);
  await expect(freshness.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(freshness).not.toBeEmpty();
  const pills = page.locator('.sb-kn-pill');
  const pillCount = await pills.count();
  expect(pillCount).toBeGreaterThan(0);
  for (let index = 0; index < pillCount; index += 1) {
    const pill = pills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }
  const choices = page.getByTestId('knowledge-choices-pref-cache-utc').locator('li');
  for (let index = 0; index < (await choices.count()); index += 1) {
    await expect(choices.nth(index).locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  }

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('view-knowledge').click();
  await expect(page.getByTestId('knowledge-view')).toBeVisible();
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

test('knowledge view passes automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      await page.getByTestId('view-knowledge').click();
      await settle(page);
      await expect(page.getByTestId('view-knowledge')).toHaveAttribute('aria-pressed', 'true');
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} knowledge view`).toEqual([]);
    }
  }
});

test('knowledge view stays read-only and preserved across layout presets and scenario changes', async ({
  page,
}) => {
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-knowledge').click();
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-knowledge')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('knowledge-view')).toBeVisible();
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-knowledge')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('knowledge-view')).toBeVisible();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});
