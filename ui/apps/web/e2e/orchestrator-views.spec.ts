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

test('orchestrator views render graph layers, agent assignments and the derived goal state read-only', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await expect(page.getByTestId('view-graph')).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('view-agents')).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('view-goals')).toHaveAttribute('aria-pressed', 'false');
  await page.getByTestId('scenario-goal').click();

  await page.getByTestId('view-graph').click();
  await expect(page.getByTestId('view-graph')).toHaveAttribute('aria-pressed', 'true');
  const graph = page.getByTestId('task-view-graph');
  await expect(graph).toBeVisible();
  const layerOrder = await graph
    .locator('[data-testid^="graph-layer-"]')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('data-testid')));
  expect(layerOrder).toEqual(['graph-layer-0', 'graph-layer-1']);
  await expect(page.getByTestId('graph-layer-0')).toContainText('Prepare patch snapshot');
  await expect(page.getByTestId('graph-layer-1')).toContainText('Independent verification');
  await expect(page.getByTestId('graph-edge-0')).toContainText('task-goal-build');
  await expect(page.getByTestId('graph-edge-0')).toContainText('task-goal-verify');
  await expect(page.getByTestId('graph-edge-0')).toContainText('Blocked');
  const edgeState = page.getByTestId('graph-edge-0').locator('.sb-dep-state');
  await expect(edgeState.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(edgeState).toHaveAttribute('data-satisfied', 'false');

  await page.getByTestId('graph-node-task-goal-verify').click();
  await expect(page.getByTestId('graph-node-task-goal-verify')).toHaveAttribute(
    'aria-current',
    'true',
  );
  await expect(page.getByTestId('task-detail')).toContainText('Independent verification');
  await page.getByTestId('graph-edge-from-0').click();
  await expect(page.getByTestId('graph-edge-from-0')).toHaveAttribute('aria-current', 'true');
  await expect(page.getByTestId('task-detail')).toContainText('Prepare patch snapshot');

  await page.getByTestId('view-agents').click();
  await expect(page.getByTestId('task-view-agents')).toBeVisible();
  await expect(page.getByTestId('agent-agent-builder')).toContainText('Builder');
  await expect(page.getByTestId('agent-agent-builder')).toContainText('Prepare patch snapshot');
  await expect(page.getByTestId('agent-agent-verifier')).toContainText('Verifier');
  await expect(page.getByTestId('agent-agent-verifier')).toContainText('Independent verification');
  await expect(page.getByTestId('agent-unassigned')).toContainText('Unassigned tasks (0)');
  await expect(page.getByTestId('agent-unassigned')).toContainText('No unassigned tasks.');

  await page.getByTestId('view-goals').click();
  await expect(page.getByTestId('task-view-goals')).toBeVisible();
  await expect(page.getByTestId('goal-title')).toHaveText('Verify the cache change');
  await expect(page.getByTestId('goal-state')).toHaveAttribute('data-state', 'blocked');
  await expect(page.getByTestId('goal-state')).toContainText('Blocked');
  await expect(page.getByTestId('goal-state').locator('.ph')).toHaveAttribute(
    'aria-hidden',
    'true',
  );
  await expect(page.getByTestId('goal-counts')).toHaveText('2 tasks · 1 completed · 1 blocked');
  await expect(page.getByTestId('goal-task-task-goal-verify')).toContainText(
    'Blocked by task-goal-build',
  );
  await page.getByTestId('goal-task-task-goal-verify').click();
  await expect(page.getByTestId('goal-task-task-goal-verify')).toHaveAttribute(
    'aria-current',
    'true',
  );
  await expect(page.getByTestId('task-detail')).toContainText('Independent verification');

  await expect(
    page.getByRole('button', {
      name: /^(approve|deny|pause|stop|cancel|steer|retry|reorder|reassign|inspect|follow)\b/i,
    }),
  ).toHaveCount(0);
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByTestId('scenario-question').click();
  await page.getByTestId('view-agents').click();
  await expect(page.getByTestId('agents-empty')).toHaveText('No recorded agent assignments.');
  await page.getByTestId('view-graph').click();
  await expect(page.getByTestId('graph-layer-0')).toContainText('Read cache lifetime');
  await expect(page.getByTestId('graph-edges')).toContainText('No recorded dependencies.');
  await expect(page.getByTestId('graph-edge-0')).toHaveCount(0);
  // The question fixture carries hidden-reasoning markers, so these checks are non-vacuous.
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  expect(await page.content()).not.toContain(HIDDEN_MARKER);

  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});

test('orchestrator views support keyboard switching, zoom and status not colour alone', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.getByTestId('scenario-goal').click();
  expect(await tabToTestId(page, 'view-graph')).toBe(true);
  const outline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(outline.style).toBe('solid');
  expect(outline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-graph')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('task-view-graph')).toBeVisible();
  await expect(page.getByTestId('graph-node-task-goal-build')).not.toBeEmpty();
  await page.getByTestId('graph-node-task-goal-build').focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('task-detail')).toContainText('Prepare patch snapshot');
  expect(await tabToTestId(page, 'graph-edge-from-0')).toBe(true);
  const edgeOutline = await page.evaluate(() => {
    const style = getComputedStyle(document.activeElement!);
    return { style: style.outlineStyle, width: Number.parseFloat(style.outlineWidth) };
  });
  expect(edgeOutline.style).toBe('solid');
  expect(edgeOutline.width).toBeGreaterThanOrEqual(2);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('graph-edge-from-0')).toHaveAttribute('aria-current', 'true');
  await expect(page.getByTestId('task-detail')).toContainText('Prepare patch snapshot');

  const edgeState = page.getByTestId('graph-edge-0').locator('.sb-dep-state');
  await expect(edgeState.locator('.ph')).toHaveCount(1);
  await expect(edgeState.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(edgeState).not.toBeEmpty();

  await page.getByTestId('view-goals').click();
  const goalState = page.getByTestId('goal-state');
  await expect(goalState.locator('.ph')).toHaveCount(1);
  await expect(goalState.locator('.ph')).toHaveAttribute('aria-hidden', 'true');
  await expect(goalState).not.toBeEmpty();

  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('scenario-goal').click();
  expect(await tabToTestId(page, 'view-agents')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-agents')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('task-view-agents')).toBeVisible();
  expect(await tabToTestId(page, 'view-goals')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('view-goals')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('task-view-goals')).toBeVisible();
  expect(await tabToTestId(page, 'goal-task-task-goal-verify')).toBe(true);
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('goal-task-task-goal-verify')).toHaveAttribute(
    'aria-current',
    'true',
  );
  await expect(page.getByTestId('task-detail')).toContainText('Independent verification');

  await page.setViewportSize({ width: 640, height: 450 });
  await page.reload();
  await expect(page.getByTestId('shell-root')).toBeVisible();
  await page.getByTestId('scenario-goal').click();
  for (const view of ['graph', 'agents', 'goals'] as const) {
    await page.getByTestId(`view-${view}`).click();
    await expect(page.getByTestId(`task-view-${view}`)).toBeVisible();
    await settle(page);
    const metrics = await page.evaluate(() => ({
      horizontalOverflow:
        document.documentElement.scrollWidth - document.documentElement.clientWidth,
      verticalOverflow:
        document.documentElement.scrollHeight - document.documentElement.clientHeight,
    }));
    expect(metrics.horizontalOverflow, `${view} horizontal overflow`).toBeLessThanOrEqual(1);
    expect(metrics.verticalOverflow, `${view} vertical overflow`).toBeLessThanOrEqual(1);
    const axe = await new AxeBuilder({ page })
      .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
      .analyze();
    expect(axe.violations, `${view} view axe at 200 percent zoom`).toEqual([]);
  }
});

test('orchestrator views pass automated accessibility in every palette and appearance', async ({
  page,
}) => {
  test.setTimeout(300_000);
  await page.getByTestId('scenario-goal').click();
  for (const family of ['relay', 'ion', 'pulsar', 'phosphor'] as const) {
    for (const appearance of ['dark', 'light'] as const) {
      await clickSetting(page, `family-${family}`);
      await clickSetting(page, `appearance-${appearance}`);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-family', family);
      await expect(page.getByTestId('shell-root')).toHaveAttribute('data-resolved', appearance);
      for (const view of ['graph', 'agents', 'goals'] as const) {
        await page.getByTestId(`view-${view}`).click();
        await settle(page);
        await expect(page.getByTestId(`view-${view}`)).toHaveAttribute('aria-pressed', 'true');
        const axe = await new AxeBuilder({ page })
          .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
          .analyze();
        expect(axe.violations, `${family}/${appearance} ${view} view`).toEqual([]);
      }
    }
  }
});

test('orchestrator views stay read-only and preserved across layout presets and scenario changes', async ({
  page,
}) => {
  await page.getByTestId('scenario-goal').click();
  await page.getByTestId('view-goals').click();
  for (const preset of ['focus', 'control-center', 'workbench'] as const) {
    await page.getByTestId(`layout-preset-${preset}`).click();
    await expect(page.getByTestId('view-goals')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('task-view-goals')).toBeVisible();
    await expect(page.getByTestId('scenario-goal')).toHaveAttribute('aria-current', 'true');
  }
  await page.getByTestId('scenario-coding').click();
  await expect(page.getByTestId('view-goals')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('goal-state')).toHaveAttribute('data-state', 'in_progress');
  await expect(page.getByTestId('pending-approval')).toContainText('Pending approval');
  await page.getByTestId('view-graph').click();
  await page.getByTestId('scenario-eta').click();
  await expect(page.getByTestId('view-graph')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('graph-layer-0')).toContainText('Migrate tide archive');
  await expect(page.getByTestId('graph-edges')).toContainText('No recorded dependencies.');
  expect(await page.evaluate(() => document.body.innerText)).not.toContain(HIDDEN_MARKER);
  await page.getByText('Reset scenario').click();
  await expect(page.getByTestId('view-conversation')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('thread')).toBeVisible();
});
