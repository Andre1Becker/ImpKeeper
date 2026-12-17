// NODE_PATH=<directory containing playwright> node prototypes/wp12/hifi/check.cjs
// Simulated fixtures only. This is not an assistive-technology or WCAG conformance audit.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const http = require('node:http');
const { pathToFileURL } = require('node:url');
const url = pathToFileURL(path.join(__dirname, 'index.html')).href;

function audit() {
  const parse = c => {
    const m = c.match(/^rgba?\(([^)]+)\)$/);
    if (m) {
      const p = m[1].split(/[\s,\/]+/).filter(Boolean).map(Number);
      return { r: p[0], g: p[1], b: p[2], a: p[3] === undefined ? 1 : p[3] };
    }
    const s = c.match(/^color\(srgb\s+([\d.eE+-]+)\s+([\d.eE+-]+)\s+([\d.eE+-]+)(?:\s*\/\s*([\d.eE+-]+))?\)$/);
    if (s) return { r: Number(s[1]) * 255, g: Number(s[2]) * 255, b: Number(s[3]) * 255, a: s[4] === undefined ? 1 : Number(s[4]) };
    return null;
  };
  const lum = ({ r, g, b }) => {
    const f = v => { v /= 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
  };
  const over = (top, base) => ({ r: top.r * top.a + base.r * (1 - top.a), g: top.g * top.a + base.g * (1 - top.a), b: top.b * top.a + base.b * (1 - top.a), a: 1 });
  function bgFor(el) {
    const layers = [];
    let node = el;
    while (node) {
      const cs = getComputedStyle(node);
      if (cs.backgroundImage && cs.backgroundImage !== 'none') return null;
      const c = parse(cs.backgroundColor);
      if (c && c.a > 0) { layers.push(c); if (c.a >= 1) break; }
      node = node.parentElement;
    }
    let base = layers.length && layers[layers.length - 1].a >= 1 ? layers.pop() : { r: 255, g: 255, b: 255, a: 1 };
    for (let i = layers.length - 1; i >= 0; i--) base = over(layers[i], base);
    return base;
  }
  let min = Infinity, worst = '', count = 0;
  for (const el of document.querySelectorAll('body *')) {
    if (!el.getClientRects().length) continue;
    if (el.closest('.sr-only, .skip-link, [inert], dialog:not([open])')) continue;
    const cs = getComputedStyle(el);
    if (cs.visibility === 'hidden' || cs.display === 'none') continue;
    const hasText = Array.from(el.childNodes).some(n => n.nodeType === 3 && n.textContent.trim());
    if (!hasText) continue;
    const bg = bgFor(el);
    if (!bg) continue;
    const fg = parse(cs.color);
    if (!fg) continue;
    const a = lum({ r: fg.r, g: fg.g, b: fg.b });
    const b = lum(bg);
    const contrast = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    count++;
    if (contrast < 4.5) return { error: `${el.tagName}.${el.className} "${el.textContent.trim().slice(0, 32)}" ${contrast.toFixed(2)}` };
    if (contrast < min) { min = contrast; worst = `${el.tagName}.${el.className} "${el.textContent.trim().slice(0, 28)}"`; }
  }
  return { min, worst, count, overflow: document.documentElement.scrollWidth > innerWidth };
}

async function fontInfo(page) {
  return page.evaluate(async () => {
    await document.fonts.ready;
    return {
      geist: document.fonts.check('14px Geist'),
      mono: document.fonts.check('12px "Geist Mono"'),
      phosphor: document.fonts.check('14px Phosphor'),
    };
  });
}

async function reachableByTab(page, wanted, limit = 90) {
  await page.evaluate(() => { document.activeElement?.blur(); });
  const seen = new Set();
  for (let i = 0; i < limit; i++) {
    await page.keyboard.press('Tab');
    const info = await page.evaluate(() => {
      const a = document.activeElement;
      if (!a || a === document.body) return null;
      const cs = getComputedStyle(a);
      return {
        id: a.id,
        cls: typeof a.className === 'string' ? a.className : '',
        tag: a.tagName,
        outline: parseFloat(cs.outlineWidth) || 0,
        style: cs.outlineStyle,
      };
    });
    if (!info) break;
    const key = info.id || info.cls + '|' + info.tag;
    seen.add(key);
    assert(info.outline >= 2 || info.style === 'auto', `focus outline missing on ${key}`);
    if (wanted.every(w => seen.has(w))) return seen;
  }
  assert.fail('Tab never reached: ' + wanted.filter(w => !seen.has(w)).join(', '));
}

async function functional(browser) {
  const page = await browser.newPage({ viewport: { width: 1360, height: 860 } });
  const errors = [];
  const requests = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', m => { if (m.type() === 'error') errors.push(m.text()); });
  page.on('request', r => { requests.push(r.url()); });
  page.setDefaultTimeout(5000);
  await page.goto(url);
  const fonts = await fontInfo(page);
  assert.deepEqual(fonts, { geist: true, mono: true, phosphor: true });

  const at = id => page.locator('#' + id);
  const text = id => at(id).innerText();
  const pill = async () => (await at('statusPill').innerText()).trim();
  const waitTask = task => page.waitForFunction(t => document.getElementById('nav-' + t).getAttribute('aria-current') === 'true', task);

  assert.equal(await page.locator('#sceneTitle').innerText(), 'Keep tide readings fresh');
  assert.equal(await pill(), 'Pending approval');
  assert.equal(await at('nav-coding').getAttribute('aria-current'), 'true');
  assert.equal(await page.locator('.crumb-project').innerText(), 'Tidepool');

  // Keyboard reachability and visible focus rings.
  await reachableByTab(page, ['toggleLeft', 'appearanceToggle', 'nav-question', 'nav-coding', 'nav-goal', 'resetScenario', 'reviewBtn']);

  await page.evaluate(() => {
    window.__notices = [];
    new MutationObserver(() => window.__notices.push(document.getElementById('announcer').textContent))
      .observe(document.getElementById('announcer'), { childList: true, subtree: true, characterData: true });
  });

  // Coverage for activity disclosure and all scenario/theme states.
  await at('activity').locator('summary').click();
  assert.match(await text('events'), /Prepared two changes/);
  await at('activity').locator('summary').click();

  // --- coding: reading/dismissing leaves pending; deny and approve are separate runs.
  await at('reviewBtn').click();
  assert.equal(await at('approvalDialog').evaluate(d => d.open), true);
  assert.equal(await page.evaluate(() => document.activeElement.id), 'dialogDismiss');
  await page.keyboard.press('Escape');
  assert.equal(await at('approvalDialog').evaluate(d => d.open), false);
  assert.equal(await pill(), 'Pending approval');
  assert.equal(await at('decision').getAttribute('data-tone'), 'idle');

  await at('reviewBtn').click();
  await at('dialogDismiss').click();
  assert.equal(await at('approvalDialog').evaluate(d => d.open), false);
  assert.equal(await pill(), 'Pending approval');

  await at('reviewBtn').click();
  await at('dialogDeny').click();
  assert.equal(await pill(), 'Denied');
  assert.match(await text('decision'), /Both files are unchanged/);
  assert.match(await text('scope'), /Rejected patch/);
  assert.equal(await at('decision').evaluate(el => el === document.activeElement || document.activeElement === el), true);

  await at('resetScenario').click();
  assert.equal(await pill(), 'Pending approval');
  await at('file-test').click();
  assert.match(await text('diff'), /expect\(TTL\)\.toBe\(30\)/);
  await at('file-config').click();
  assert.match(await text('diff'), /export const TTL = 30/);
  await at('reviewBtn').click();
  await at('dialogApprove').click();
  assert.equal(await pill(), 'Edit simulated');
  assert.match(await text('decision'), /Approved once/);
  assert.match(await text('scope'), /Simulated patch applied/);

  // --- question: streamed answer, grouped activity, active project retained.
  await at('nav-question').click();
  await waitTask('question');
  assert.equal(await page.locator('.crumb-project').innerText(), 'Tidepool');
  await page.evaluate(() => { window.__notices = []; });
  await at('askBtn').click();
  assert.equal(await at('statusPill').getAttribute('data-tone'), 'live');
  await page.waitForFunction(() => document.querySelector('#statusPill').textContent.trim() === 'Answered');
  assert.match(await text('answerText'), /^Tidepool caches each reading for one minute\. The TTL setting in src\/config\.js is 60 seconds\.$/);
  await at('activity').locator('summary').click();
  assert.match(await text('events'), /Answer complete/);
  await at('activity').locator('summary').click();
  const notices = await page.evaluate(() => window.__notices.slice());
  assert.deepEqual(notices.slice(0, 2), ['Answer started', 'Answer complete']);
  const minNotices = await page.locator('#answerText').evaluate(el => getComputedStyle(el).animationName);
  assert.equal(minNotices, 'none');
  await at('askBtn').click();
  await page.waitForFunction(() => document.querySelector('#statusPill').textContent.trim() === 'Answered');

  // --- goal: blocked agent and prerequisite gate.
  await at('nav-goal').click();
  await waitTask('goal');
  assert.equal(await pill(), 'Blocked');
  assert.equal(await at('verifyBtn').isDisabled(), true);
  assert.match(await text('builderState'), /Preparing patch/);
  assert.match(await text('verifierState'), /Blocked by patch author/);
  assert.match(await text('report'), /Inspect the prerequisite/);
  await at('inspectPrereq').click();
  assert.match(await text('prereq'), /Prepare config and test changes/);
  await at('finishPatch').click();
  assert.equal(await pill(), 'Ready to verify');
  assert.equal(await at('verifyBtn').isDisabled(), false);
  assert.match(await text('report'), /The patch is ready/);
  await at('verifyBtn').click();
  assert.equal(await pill(), 'Goal complete');
  assert.match(await text('verifierState'), /Passed/);
  assert.match(await text('report'), /confirmed the 30-second lifetime/);
  await at('resetScenario').click();
  assert.equal(await pill(), 'Blocked');
  assert.equal(await at('verifyBtn').isDisabled(), true);

  // --- panel visibility, keyboard shortcut, resize handles.
  await at('toggleLeft').click();
  assert.equal(await at('toggleLeft').getAttribute('aria-expanded'), 'false');
  assert.equal(await at('sidebar').evaluate(el => el.inert), true);
  await page.waitForFunction(() => document.getElementById('sidebar').getBoundingClientRect().width < 2);
  await page.keyboard.press('Control+b');
  assert.equal(await at('toggleLeft').getAttribute('aria-expanded'), 'true');
  assert.equal(await at('sidebar').evaluate(el => el.inert), false);
  await page.waitForTimeout(300);
  await page.focus('[data-resize="left"]');
  await page.keyboard.press('ArrowRight');
  assert.equal(await page.locator('[data-resize="left"]').getAttribute('aria-valuenow'), '280');
  await page.focus('[data-resize="right"]');
  await page.keyboard.press('ArrowLeft');
  assert.equal(await page.locator('[data-resize="right"]').getAttribute('aria-valuenow'), '404');
  await at('toggleRight').click();
  assert.equal(await at('toggleRight').getAttribute('aria-expanded'), 'false');
  assert.equal(await at('inspector').evaluate(el => el.inert), true);
  await at('toggleRight').click();
  assert.equal(await at('inspector').evaluate(el => el.inert), false);
  await page.waitForTimeout(320);
  // pointer resize on the left separator
  const box = await page.locator('[data-resize="left"]').boundingBox();
  await page.mouse.move(box.x + 4, box.y + 120);
  await page.mouse.down();
  await page.mouse.move(box.x + 44, box.y + 120, { steps: 4 });
  await page.mouse.up();
  const dragged = Number(await page.locator('[data-resize="left"]').getAttribute('aria-valuenow'));
  assert(dragged > 280, 'pointer resize did not change width: ' + dragged);

  // --- appearance and motion controls
  await at('appearanceMenu').locator('summary').click();
  await page.locator('[data-motion="calm"]').click();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.motion), 'calm');
  await at('reduceToggle').check();
  assert.equal(await page.evaluate(() => document.documentElement.dataset.reduced), 'true');
  assert.equal(await page.locator('.workbench').evaluate(el => getComputedStyle(el).transitionDuration), '0s');
  await at('reduceToggle').uncheck();
  await page.keyboard.press('Escape');
  assert.equal(await at('appearanceMenu').evaluate(el => el.open), false);
  await page.locator('[data-motion="expressive"]').count(); // menu stays usable when reopened
  await at('appearanceMenu').locator('summary').click();
  await page.locator('[data-motion="expressive"]').click();
  await page.keyboard.press('Escape');

  // --- theme loop: every family in dark and light, audit all three scenarios.
  let globalMin = Infinity;
  const families = ['relay', 'ion', 'pulsar', 'phosphor'];
  for (const family of families) {
    await page.locator(`.pal-btn[data-family="${family}"]`).click();
    assert.equal(await page.evaluate(() => document.documentElement.dataset.family), family);
    for (const appearance of ['light', 'dark']) {
      await at('appearanceMenu').locator('summary').click();
      await page.locator(`[data-appearance="${appearance}"]`).click();
      await page.keyboard.press('Escape');
      assert.equal(await page.evaluate(() => document.documentElement.dataset.resolved), appearance);
      await page.waitForTimeout(220);
      for (const task of ['coding', 'question', 'goal']) {
        await at('nav-' + task).click();
        await waitTask(task);
        await page.waitForTimeout(220);
        const result = await page.evaluate(audit);
        assert(!result.error, result.error);
        assert.equal(result.overflow, false, 'overflow ' + family + ' ' + appearance + ' ' + task);
        globalMin = Math.min(globalMin, result.min);
      }
    }
  }
  assert(globalMin >= 4.5, 'minimum contrast too low: ' + globalMin);
  console.log('Minimum sampled contrast', globalMin.toFixed(2));

  // quick toggle returns to the opposite resolved appearance
  const before = await page.evaluate(() => document.documentElement.dataset.resolved);
  await at('appearanceToggle').click();
  const after = await page.evaluate(() => document.documentElement.dataset.resolved);
  assert.notEqual(before, after);

  // --- narrow viewports: no horizontal overflow, drawers open via toggles.
  for (const width of [640, 390, 320]) {
    await page.setViewportSize({ width, height: 720 });
    await page.waitForTimeout(220);
    if ((await at('toggleLeft').getAttribute('aria-expanded')) === 'false') await at('toggleLeft').click();
    assert.equal(await at('toggleLeft').getAttribute('aria-expanded'), 'true');
    for (const task of ['question', 'coding', 'goal']) {
      await page.click('#nav-' + task);
      await waitTask(task);
      await page.waitForTimeout(220);
      const narrowAudit = await page.evaluate(audit);
      assert(!narrowAudit.error, 'mobile contrast ' + width + ' ' + task + ': ' + narrowAudit.error);
      assert.equal(narrowAudit.overflow, false, 'overflow at ' + width + ' ' + task);
    }
    await page.locator('#scrim').click({ position: { x: width - 6, y: 300 } });
    assert.equal(await at('toggleLeft').getAttribute('aria-expanded'), 'false');
    await at('toggleRight').click();
    assert.equal(await at('toggleRight').getAttribute('aria-expanded'), 'true');
    await page.waitForTimeout(260);
    assert(!(await page.evaluate(audit)).error, 'open drawer contrast at ' + width);
    await page.keyboard.press('Escape');
    assert.equal(await at('toggleRight').getAttribute('aria-expanded'), 'false');
  }
  await page.setViewportSize({ width: 1360, height: 860 });
  await page.waitForTimeout(320);

  // --- intermediate desktop widths (1001–1600 px) keep the three-column shell inside the viewport.
  await page.evaluate(() => { document.documentElement.style.zoom = ''; });
  await page.setViewportSize({ width: 1360, height: 860 });
  await page.waitForTimeout(320);
  for (const width of [1001, 1100, 1280, 1600]) {
    await page.setViewportSize({ width, height: 820 });
    await page.waitForTimeout(320);
    await page.click('#nav-coding');
    await waitTask('coding');
    await page.waitForTimeout(220);
    const wideAudit = await page.evaluate(audit);
    assert(!wideAudit.error, `${width}px contrast: ${wideAudit.error}`);
    assert.equal(wideAudit.overflow, false, 'overflow at ' + width);
  }
  await page.setViewportSize({ width: 1360, height: 860 });
  await page.waitForTimeout(320);

  // --- 200% browser zoom equivalent: 640 CSS px viewport at device scale 2.
  const zoomContext = await browser.newContext({ viewport: { width: 640, height: 430 }, deviceScaleFactor: 2 });
  const zoomPage = await zoomContext.newPage();
  await zoomPage.goto(url);
  await zoomPage.evaluate(() => document.fonts.ready);
  await zoomPage.waitForTimeout(220);
  const zoomAudit = await zoomPage.evaluate(audit);
  assert(!zoomAudit.error, zoomAudit.error);
  assert.equal(zoomAudit.overflow, false, 'overflow at 200% zoom equivalent');
  await zoomContext.close();

  // --- reduced motion in a real system preference context.
  const reducedPage = await browser.newPage({ viewport: { width: 1280, height: 800 }, reducedMotion: 'reduce' });
  await reducedPage.goto(url);
  await reducedPage.waitForTimeout(150);
  await reducedPage.click('#nav-question');
  await reducedPage.waitForFunction(() => document.querySelector('#nav-question').getAttribute('aria-current') === 'true');
  await reducedPage.click('#askBtn');
  await reducedPage.waitForFunction(() => document.querySelector('#statusPill').textContent.trim() === 'Answered');
  assert.equal(await reducedPage.locator('#statusPill').evaluate(el => getComputedStyle(el).animationName), 'none');
  assert.equal(await reducedPage.locator('.workbench').evaluate(el => getComputedStyle(el).transitionDuration), '0s');
  await reducedPage.close();

  assert.deepEqual(errors, []);
  for (const r of requests) assert(r.startsWith('file:'), 'unexpected request ' + r);
  await page.close();
  console.log('Functional, theme, responsive and reduced-motion checks passed');
}

async function httpCheck(browser) {
  const mime = new Map([['index.html', 'text/html'], ['styles.css', 'text/css'], ['app.js', 'text/javascript'], ['.css', 'text/css'], ['.woff2', 'font/woff2']]);
  const requests = [];
  const server = http.createServer((req, res) => {
    const rel = decodeURIComponent(req.url.split('?')[0].slice(1)) || 'index.html';
    const file = path.join(__dirname, rel);
    if (!file.startsWith(__dirname) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) return res.writeHead(404).end();
    const ext = path.extname(file);
    res.setHeader('Content-Type', mime.get(rel) || mime.get(ext) || 'application/octet-stream');
    fs.createReadStream(file).pipe(res);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${server.address().port}/`;
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('request', r => requests.push(r.url()));
  try {
    await page.goto(base + 'index.html?task=question&family=ion&appearance=light&motion=calm');
    await page.evaluate(() => document.fonts.ready);
    assert.equal(await page.locator('#sceneTitle').innerText(), 'How long do we cache tide readings?');
    assert.equal(await page.evaluate(() => document.documentElement.dataset.family), 'ion');
    assert.equal(await page.evaluate(() => document.documentElement.dataset.resolved), 'light');
    assert.equal(await page.evaluate(() => document.documentElement.dataset.motion), 'calm');
    assert.deepEqual(await fontInfo(page), { geist: true, mono: true, phosphor: true });
    for (const r of requests) assert(r.startsWith(base), 'unexpected request ' + r);
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
    server.close();
  }
  console.log('Loopback HTTP, initial state parameters and local-only requests passed');
}

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  try {
    await functional(browser);
    await httpCheck(browser);
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });