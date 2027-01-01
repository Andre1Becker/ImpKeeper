import { expect, test, type Page } from 'playwright/test';
import AxeBuilder from '@axe-core/playwright';

const ID = `c-${'1'.repeat(32)}`;
const conversation = {
  conversation_id: ID,
  project_id: 'alpha',
  title: 'Release planning',
  model: null,
  created_at: 1_767_225_600,
};
const turn = (turn_no: number, content: string, status = 'complete') => ({
  turn_no,
  role: turn_no % 2 ? 'user' : 'assistant',
  content,
  status,
  reason: null,
  model: turn_no % 2 ? null : 'model-a',
  model_version: turn_no % 2 ? null : '1',
  input_tokens: null,
  output_tokens: null,
  created_at: 1_767_225_600,
  updated_at: 1_767_225_600,
  proposal: null,
});
const history = Array.from({ length: 12 }, (_, i) =>
  turn(
    i + 1,
    i % 2
      ? 'The <b>gate</b> is green.\nOne point is open: the release notes still miss the upgrade step.'
      : 'Where do we stand with the release?',
  ),
);
const frame = (seq: number, turn_no: number, kind: string, data: unknown) =>
  `id: ${seq}\nevent: conversation_event\ndata: ${JSON.stringify({
    contract_version: 34,
    cursor: `cursor-${seq}`,
    event: { seq, conversation_id: ID, turn_no, kind, data },
  })}\n\n`;

async function install(page: Page): Promise<string[]> {
  const sent: string[] = [];
  await page.route(/\/api\/v1\//, async (route) => {
    const url = new URL(route.request().url());
    const post = route.request().method() === 'POST';
    const json = (status: number, body: unknown) =>
      route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) });
    if (url.pathname.endsWith('/auth/session')) {
      return json(200, {
        session_id: 'session-1',
        csrf_token: 'csrf-1-abcdef0123456789',
        projects: ['alpha'],
      });
    }
    if (url.pathname.endsWith('/tasks')) {
      return json(200, { contract_version: 34, project_id: 'alpha', tasks: [], truncated: false });
    }
    if (url.pathname.endsWith('/events')) {
      const running = sent.length > 0 && url.searchParams.get('cursor') === 'cursor-0';
      return route.fulfill({
        status: 200,
        contentType: 'text/event-stream',
        body: running
          ? `: ping\n\n${frame(1, 14, 'turn', turn(14, '', 'streaming'))}${frame(2, 14, 'delta', { text: 'Drafting the step' })}`
          : ': ping\n\n',
      });
    }
    if (url.pathname.endsWith('/messages')) {
      sent.push(route.request().postData() ?? '');
      return json(202, {
        contract_version: 34,
        user_turn: turn(13, 'Add it'),
        turn: turn(14, '', 'streaming'),
      });
    }
    if (url.pathname.endsWith('/cancel')) {
      return json(200, {
        contract_version: 34,
        turn: turn(14, 'Drafting the step', 'cancelled'),
      });
    }
    if (url.pathname.endsWith('/conversations') && !post) {
      return json(200, {
        contract_version: 34,
        conversations: [conversation],
        models: ['model-a', 'model-b'],
        profile_model: null,
      });
    }
    if (url.pathname.endsWith(ID)) {
      return json(200, {
        contract_version: 34,
        conversation,
        tasks: [],
        turns: history,
        cursor: 'cursor-0',
      });
    }
    return json(404, { error: 'not_found' });
  });
  return sent;
}

test('live chat shows history, sends by keyboard, cancels a reply and fits a phone', async ({
  page,
}) => {
  const shots = process.env.CHAT_SCREENSHOT_DIR;
  const sent = await install(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/?live=1&project=alpha');

  await expect(page.getByTestId('chat-view-chat')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('chat-turn-2')).toContainText('The <b>gate</b> is green.');
  const log = page.getByTestId('chat-log');
  const gap = () => log.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight);
  expect(await gap()).toBeLessThan(2);
  await expect(page.getByTestId('chat-input')).toBeInViewport();

  await page.getByTestId('chat-input').focus();
  await page.keyboard.type('Add it');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('chat-turn-14')).toContainText('Drafting the step');
  await expect(page.getByTestId('chat-input')).toHaveValue('');
  expect(sent).toEqual([JSON.stringify({ text: 'Add it' })]);
  await expect(page.getByTestId('chat-cancel')).toBeVisible();
  if (shots) {
    await page.screenshot({ path: `${shots}/chat-desktop.png` });
  }
  await page.getByTestId('chat-cancel').press('Enter');
  await expect(page.getByTestId('chat-turn-14')).toContainText('Cancelled');
  await expect(page.getByTestId('chat-turn-14')).toContainText('Drafting the step');
  await expect(page.getByTestId('chat-send')).toBeVisible();
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);

  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByTestId('chat-input').scrollIntoViewIfNeeded();
  await expect(page.getByTestId('chat-input')).toBeInViewport();
  await expect(page.getByTestId('chat-send')).toBeInViewport();
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
  ).toBeLessThanOrEqual(0);
  if (shots) {
    await page.screenshot({ path: `${shots}/chat-phone.png` });
  }
});

const HASH = 'a'.repeat(64);
const approval = {
  approval_id: 'apr-1',
  project_id: 'alpha',
  task_id: 'task-1',
  tool: 'read_test_report',
  operation: 'read',
  target: 'report.xml',
  parameters: { path: 'report.xml' },
  credential_scope: [],
  risk: 'R1_low',
  scope_hash: HASH,
  status: 'pending',
  created_at: 1_767_225_600,
  expires_at: null,
  one_time: true,
  decided_at: null,
  decided_by: null,
};
const task = {
  after_turn_no: 12,
  created_at: 1_767_225_600,
  goal: 'Cite the failing test.',
  task: {
    task_id: 'task-1',
    status: 'waiting_for_approval',
    step: 0,
    version: 1,
    attempt: 1,
    wait_reason: null,
    resume_policy: 'manual',
    next_eligible_at: null,
    updated_at: 1_767_225_600,
  },
  progress: [],
  next_step: 'execute the bound goal',
  approvals: [approval],
  latest_approval: { approval_id: 'apr-1', status: 'pending' },
  result: null,
};

test('a task started in chat is approved by keyboard and fits a phone', async ({ page }) => {
  const shots = process.env.CHAT_SCREENSHOT_DIR;
  await install(page);
  const writes: string[] = [];
  await page.route(/\/(tasks|decision)$/, async (route) => {
    if (route.request().method() !== 'POST') {
      return route.fallback();
    }
    const decision = route.request().url().endsWith('/decision');
    writes.push(route.request().postData() ?? '');
    const taskId = decision ? '' : JSON.parse(writes[0]!).task_id;
    await route.fulfill({
      status: decision ? 200 : 201,
      contentType: 'application/json',
      body: JSON.stringify(
        decision
          ? {
              contract_version: 34,
              approval: {
                ...approval,
                task_id: JSON.parse(writes[0]!).task_id,
                status: 'approved',
                decided_at: 1_767_225_600,
                decided_by: 'owner',
              },
            }
          : {
              contract_version: 34,
              task: {
                ...task,
                task: { ...task.task, task_id: taskId },
                approvals: [{ ...approval, task_id: taskId }],
              },
            },
      ),
    });
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/?live=1&project=alpha');
  await expect(page.getByTestId('chat-turn-12')).toBeVisible();

  await page.getByTestId('chat-task-open').press('Enter');
  await expect(page.getByTestId('chat-task-goal')).toBeFocused();
  await page.keyboard.type('Cite the failing test.');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('chat-task-confirm')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('chat-notice')).toHaveText('Task started.');
  await expect(page.getByTestId('chat-approval-waiting')).toContainText('1 approval is waiting');

  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByTestId('chat-approval-approve-apr-1').press('Enter');
  await expect(page.getByTestId('chat-approval-confirm')).toBeFocused();
  await expect(page.getByTestId('chat-approval-confirm')).toBeInViewport();
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
  ).toBeLessThanOrEqual(0);
  if (shots) {
    await page.screenshot({ path: `${shots}/chat-task-phone.png` });
  }
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);
  await page.setViewportSize({ width: 1440, height: 900 });
  if (shots) {
    await page.screenshot({ path: `${shots}/chat-task-desktop.png` });
  }
  await page.getByTestId('chat-approval-confirm').press('Enter');
  await expect(page.getByTestId('chat-notice')).toContainText('approved');
  await expect(page.getByTestId('chat-approval-approve-apr-1')).toHaveCount(0);
  expect(writes).toHaveLength(2);
});

test('a suggested task is started by keyboard on a phone and stays started after reload', async ({
  page,
}) => {
  const shots = process.env.CHAT_SCREENSHOT_DIR;
  await install(page);
  const goal = 'Cite the failing test of the release candidate and name the missing upgrade step.';
  const writes: string[] = [];
  let taskId: string | null = null;
  const entry = () => ({ ...task, approvals: [], task: { ...task.task, task_id: taskId } });
  await page.route(new RegExp(`${ID}(/tasks)?$`), async (route) => {
    const post = route.request().method() === 'POST';
    if (post) {
      writes.push(route.request().postData() ?? '');
      taskId = JSON.parse(writes.at(-1)!).task_id as string;
    }
    await route.fulfill({
      status: post ? 201 : 200,
      contentType: 'application/json',
      body: JSON.stringify(
        post
          ? { contract_version: 34, task: entry() }
          : {
              contract_version: 34,
              conversation,
              tasks: taskId === null ? [] : [entry()],
              turns: [
                ...history.slice(0, 11),
                { ...turn(12, ''), proposal: { goal, task_id: taskId } },
              ],
              cursor: 'cursor-0',
            },
      ),
    });
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/?live=1&project=alpha');

  const card = page.getByTestId('chat-proposal-12');
  await expect(card).toContainText('Task suggested by the model');
  await expect(card).toContainText(goal);
  await expect(card).toContainText('Nothing has run');
  if (shots) {
    await card.scrollIntoViewIfNeeded();
    await page.screenshot({ path: `${shots}/chat-proposal-phone.png` });
  }
  await page.getByTestId('chat-proposal-start-12').press('Enter');
  await expect(page.getByTestId('chat-task-confirm')).toBeFocused();
  await expect(page.getByTestId('chat-task-confirm')).toBeInViewport();
  expect(writes).toHaveLength(0);
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
  ).toBeLessThanOrEqual(0);
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);
  await page.keyboard.press('Enter');
  await expect(card).toHaveAttribute('data-state', 'started');
  expect(writes).toHaveLength(1);
  expect(JSON.parse(writes[0]!)).toEqual({ task_id: taskId, goal, proposal_turn_no: 12 });

  await page.reload();
  await expect(card).toHaveAttribute('data-state', 'started');
  await expect(page.getByTestId('chat-proposal-start-12')).toHaveCount(0);
  expect(writes).toHaveLength(1);
});

test('the confirmed report result of a chat task is shown and survives a reload', async ({
  page,
}) => {
  await install(page);
  const result = { test: 'validation::rejects_empty', file: 'src/validation.rs', line: 12 };
  const done = {
    ...task,
    approvals: [],
    next_step: null,
    task: { ...task.task, status: 'completed' },
    result,
  };
  await page.route(new RegExp(`${ID}$`), (route) =>
    route.fulfill({
      status: 200,
      contentType: 'application/json',
      body: JSON.stringify({
        contract_version: 34,
        conversation,
        tasks: [done],
        turns: history,
        cursor: 'cursor-0',
      }),
    }),
  );
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/?live=1&project=alpha');

  const shown = page.getByTestId('chat-result-task-1');
  await expect(shown).toContainText('not a model answer');
  await expect(shown).toContainText('validation::rejects_empty in src/validation.rs, line 12');
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
  ).toBeLessThanOrEqual(0);
  await page.reload();
  await expect(shown).toContainText('line 12');
});

test('a denial stays at its task and a failed history read is retried by keyboard on a phone', async ({
  page,
}) => {
  await install(page);
  let down = true;
  let denied = false;
  const writes: string[] = [];
  const parked = () => ({
    ...task,
    task: { ...task.task, status: 'waiting', wait_reason: 'approval' },
    approvals: denied ? [] : [approval],
    latest_approval: { approval_id: 'apr-1', status: denied ? 'denied' : 'pending' },
  });
  await page.route(new RegExp(`(${ID}|/decision)$`), async (route) => {
    const post = route.request().method() === 'POST';
    if (post) {
      writes.push(route.request().postData() ?? '');
      denied = true;
    }
    const decided = { ...approval, status: 'denied', decided_at: 1_767_225_600 };
    const stored = {
      contract_version: 34,
      conversation,
      tasks: [parked()],
      turns: history,
      cursor: 'cursor-0',
    };
    await route.fulfill({
      status: !post && down ? 503 : 200,
      contentType: 'application/json',
      body: JSON.stringify(
        post
          ? { contract_version: 34, approval: decided }
          : down
            ? { error: 'source_unavailable' }
            : stored,
      ),
    });
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/?live=1&project=alpha');

  await expect(page.getByTestId('chat-history-unavailable')).toContainText('History unavailable');
  await expect(page.getByTestId('chat-log')).toHaveText('History unavailable.');
  const retry = page.getByRole('button', { name: 'Reload conversation' });
  await retry.scrollIntoViewIfNeeded();
  await expect(retry).toBeInViewport();
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
  ).toBeLessThanOrEqual(0);
  down = false;
  await retry.press('Enter');
  await expect(page.getByTestId('chat-turn-12')).toBeVisible();
  expect(writes).toHaveLength(0);

  await page.getByTestId('chat-approval-deny-apr-1').press('Enter');
  await page.getByTestId('chat-approval-confirm').press('Enter');
  await expect(page.getByTestId('chat-decision-apr-1')).toContainText('denied');
  await expect(page.getByTestId('chat-task-task-1')).toBeFocused();
  const axe = await new AxeBuilder({ page })
    .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
    .analyze();
  expect(axe.violations).toEqual([]);

  await page.reload();
  const denial = page.getByTestId('chat-latest-approval-task-1');
  await expect(denial).toContainText('apr-1 of this task was denied');
  await denial.scrollIntoViewIfNeeded();
  await expect(denial).toBeInViewport();
  await expect(page.getByTestId('chat-no-approval-task-1')).toHaveCount(0);
  await expect(page.getByTestId('chat-approval-deny-apr-1')).toHaveCount(0);
  await expect(page.getByTestId('chat-decision-apr-1')).toHaveCount(0);
  expect(writes).toHaveLength(1);
});
