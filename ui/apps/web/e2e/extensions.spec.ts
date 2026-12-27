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

test('extension view renders installed metadata, provenance and advisories read-only', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-extensions')).toHaveAttribute('aria-pressed', 'false');
  await page.getByTestId('view-extensions').click();
  await expect(page.getByTestId('view-extensions')).toHaveAttribute('aria-pressed', 'true');
  const view = page.getByTestId('extension-view');
  await expect(view).toBeVisible();
  await expect(page.getByTestId('thread')).toHaveCount(0);
  await expect(view.locator('button')).toHaveCount(0);

  const rowOrder = await page
    .locator('[data-testid^="extension-row-"]')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(rowOrder).toEqual([
    'extension-row-plugin-cache-warmer-0.3.0',
    'extension-row-skill-diff-reviewer-1.2.0',
    'extension-row-tool-lint-fix-0.9.3',
  ]);

  const skillRow = page.getByTestId('extension-row-skill-diff-reviewer-1.2.0');
  await expect(skillRow).toContainText('Diff Reviewer');
  await expect(skillRow).toContainText('Type: Skill');
  await expect(skillRow).toContainText('Origin: Local directory · Install scope: Project');
  await expect(page.getByTestId('extension-install-state-skill-diff-reviewer-1.2.0')).toHaveText(
    'Installed (disabled)',
  );
  const activation = page.getByTestId('extension-activation-skill-diff-reviewer-1.2.0');
  await expect(activation).toHaveAttribute('data-activation-summary', 'active');
  await expect(activation).toContainText('Activation: Active');
  const scope = page.getByTestId(
    'extension-scope-skill-diff-reviewer-1.2.0-project-project-tidepool',
  );
  await expect(scope).toContainText('project-tidepool');
  await expect(scope.locator('.sb-ext-pill')).toHaveAttribute('data-state', 'active');
  await expect(page.getByTestId('extension-review-skill-diff-reviewer-1.2.0')).toContainText(
    'Reviewed',
  );
  await expect(
    page.getByTestId('extension-permission-summary-skill-diff-reviewer-1.2.0'),
  ).toHaveText('Permissions (2): File read × 1, Network × 1');
  await expect(page.getByTestId('extension-permissions-skill-diff-reviewer-1.2.0')).toContainText(
    'File read: src/**',
  );
  const skillProvenance = page.getByTestId('extension-provenance-skill-diff-reviewer-1.2.0');
  await expect(skillProvenance).toContainText('Verified');
  await expect(skillProvenance).toContainText('Publisher: tidepool-publisher');
  await expect(skillProvenance).toContainText('Signers: tidepool-signer');
  await expect(skillProvenance).toContainText(
    'License: Apache-2.0 · Integrity digest: Recorded · Local edited: No',
  );
  const skillEffective = page.getByTestId('extension-effective-trust-skill-diff-reviewer-1.2.0');
  await expect(skillEffective).toHaveAttribute('data-effective-trust', 'verified');
  await expect(skillEffective).toHaveAttribute('data-trust-forced', 'false');
  await expect(page.getByTestId('extension-compatibility-skill-diff-reviewer-1.2.0')).toContainText(
    'Fully compatible',
  );
  await expect(
    page.getByTestId('extension-advisory-match-skill-diff-reviewer-1.2.0-advisory-001'),
  ).toContainText('Medium');

  const quarantinedEffective = page.getByTestId(
    'extension-effective-trust-plugin-cache-warmer-0.3.0',
  );
  await expect(quarantinedEffective).toHaveAttribute('data-effective-trust', 'quarantined');
  await expect(quarantinedEffective).toHaveAttribute('data-trust-forced', 'true');
  await expect(quarantinedEffective).toContainText('forced by revocation');
  await expect(page.getByTestId('extension-activation-plugin-cache-warmer-0.3.0')).toHaveAttribute(
    'data-activation-summary',
    'revoked',
  );
  await expect(
    page.getByTestId('extension-advisory-match-plugin-cache-warmer-0.3.0-revocation-001'),
  ).toContainText('Critical');

  await expect(page.getByTestId('extension-review-tool-lint-fix-0.9.3')).toContainText(
    'Unreviewed',
  );
  await expect(page.getByTestId('extension-provenance-tool-lint-fix-0.9.3')).toContainText(
    'License: MIT · Integrity digest: Not recorded · Local edited: Yes',
  );

  await expect(page.getByTestId('extension-advisory-section')).toContainText(
    'Advisories and revocations (2)',
  );
  await expect(page.getByTestId('extension-advisory-advisory-001')).toContainText(
    'skill-diff-reviewer@1.2.0',
  );
  await expect(page.getByTestId('extension-advisory-revocation-001')).toContainText(
    'plugin-cache-warmer@0.3.0',
  );
  await expect(page.getByTestId('extension-advisory-revocation-001')).toContainText(
    'Reason: malicious-behavior · Issuer: tidepool-security',
  );

  await expect(page.getByTestId('extension-readonly-note')).toContainText(
    'Read-only extension view',
  );
  await expect(page.getByTestId('extension-readonly-note')).toContainText('carried forward');
  await expect(page.getByTestId('extension-readonly-note')).toContainText('Local simulation');
  await expect(
    page.getByRole('button', {
      name: /^(install|activate|deactivate|revoke|edit|delete|load|uninstall|update|approve|deny|pause|stop|cancel|steer)\b/i,
    }),
  ).toHaveCount(0);
  for (const forbidden of [
    'Install extension',
    'Activate extension',
    'Deactivate extension',
    'Revoke extension',
    'Delete extension',
  ]) {
    await expect(page.getByRole('button', { name: forbidden, exact: true })).toHaveCount(0);
  }
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('extension view supports keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  expect(await tabToTestId(page, 'view-extensions')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-extensions')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('extension-view')).toBeVisible();

  const activation = page.getByTestId('extension-activation-skill-diff-reviewer-1.2.0');
  await expect(activation.locator('.ph')).toHaveCount(1);
  await expect(activation.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(activation).not.toBeEmpty();
  const pills = page.locator('.sb-ext-pill');
  const pillCount = await pills.count();
  expect(pillCount).toBeGreaterThan(0);
  for (let index = 0; index < pillCount; index += 1) {
    const pill = pills.nth(index);
    await expect(pill.locator('.ph')).toHaveCount(1);
    await expect(pill.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
    await expect(pill).not.toBeEmpty();
  }

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('view-extensions').click();
  await expect(page.getByTestId('extension-view')).toBeVisible();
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

test('extension view passes automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      await page.getByTestId('view-extensions').click();
      await settle(page);
      await expect(page.getByTestId('view-extensions')).toHaveAttribute('aria-pressed', 'true');
      const axe = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(axe.violations, `${family}/${appearance} extension view`).toEqual([]);
    }
  }
});

test('extension view stays read-only and preserved across layout presets and scenario changes', async ({
  page,
}) => {
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-extensions').click();
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-extensions')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('extension-view')).toBeVisible();
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-extensions')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('extension-view')).toBeVisible();
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('extension view honours reduced motion with no active animations', async ({ page }) => {
  test.setTimeout(120_000);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await expect(page.getByTestId('shell-root')).toHaveAttribute('data-reduce-motion', 'true');
  await page.getByTestId('view-extensions').click();
  await expect(page.getByTestId('extension-view')).toBeVisible();
  await settle(page);
  const motion = await page.evaluate(() => {
    const view = document.querySelector('[data-testid="extension-view"]');
    const preset = document.querySelector('[data-testid="layout-preset-focus"]');
    if (!view || !preset) {
      return null;
    }
    const nodes = [view, ...view.querySelectorAll('*')];
    const transitioning = nodes.filter((node) => {
      const style = getComputedStyle(node);
      return (
        style.animationName !== 'none' ||
        style.transitionDuration.split(',').some((value) => Number.parseFloat(value) > 0)
      );
    }).length;
    const running = (document.getAnimations?.() ?? []).filter(
      (animation) => animation.playState === 'running',
    ).length;
    return {
      transitioning,
      running,
      presetDuration: getComputedStyle(preset).transitionDuration,
    };
  });
  expect(motion).not.toBeNull();
  expect(motion?.transitioning).toBe(0);
  expect(motion?.running).toBe(0);
  expect(motion?.presetDuration).toBe('0s');
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);
});
