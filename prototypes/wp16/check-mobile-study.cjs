// NODE_PATH=<directory containing playwright> node prototypes/wp16/check-mobile-study.cjs
// Simulation checks for the fixture-only mobile layout/density study.
// Not a contrast, WCAG or assistive-technology audit.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const url = pathToFileURL(path.join(__dirname, 'mobile-study.html')).href;

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  try {
    const page = await browser.newPage({ viewport: { width: 1280, height: 1100 } });
    const errors = [];
    const requests = [];
    page.on('pageerror', e => errors.push(e.message));
    page.on('console', m => { if (m.type() === 'error') errors.push(m.text()); });
    page.on('request', r => requests.push(r.url()));
    await page.goto(url);
    await page.evaluate(() => document.fonts.ready);

    assert.equal(await page.locator('.phone').count(), 3);
    assert.deepEqual(await page.locator('.option .letter').allInnerTexts(), ['A', 'B', 'C']);
    assert.equal((await page.locator('.opt-a .opt-tag').innerText()).toLowerCase(), 'recommended');

    const states = ['question-resting', 'question-running', 'coding', 'goal'];
    let combos = 0;
    for (const state of states) {
      await page.locator(`.controls [data-state="${state}"]`).click();
      for (const sheet of [false, true]) {
        if (sheet) await page.locator('#sheet-toggle').click();
        for (const hold of [false, true]) {
          if (hold) await page.locator('#hold-toggle').click();
          const seen = await page.evaluate(() => ({
            states: Array.from(document.querySelectorAll('.phone')).map(p => p.getAttribute('data-state')),
            sheets: Array.from(document.querySelectorAll('.phone')).map(p => p.classList.contains('show-sheet')),
            holds: Array.from(document.querySelectorAll('.phone')).map(p => p.getAttribute('data-hold')),
            sheetVisible: Array.from(document.querySelectorAll('.phone .sheet')).map(s => getComputedStyle(s).display !== 'none'),
            holdLabels: Array.from(document.querySelectorAll('.phone .hold-text')).map(t => t.textContent),
            title: document.title,
          }));
          assert.deepEqual(seen.states, [state, state, state]);
          assert.deepEqual(seen.sheets, [sheet, sheet, sheet]);
          assert.deepEqual(seen.sheetVisible, [sheet, sheet, sheet]);
          assert.deepEqual(seen.holds, [String(hold), String(hold), String(hold)]);
          assert.deepEqual(seen.holdLabels, [hold ? 'Keep holding…' : 'Hold to stop', hold ? 'Keep holding…' : 'Hold to stop', hold ? 'Keep holding…' : 'Hold to stop']);
          assert.match(seen.title, new RegExp(`Mobile study . ${state} . sheet ${sheet ? 'on' : 'off'} . hold ${hold ? 'on' : 'off'}`));
          combos++;
          if (hold) await page.locator('#hold-toggle').click();
        }
        if (sheet) await page.locator('#sheet-toggle').click();
      }
    }
    assert.equal(combos, 16);

    // Keyboard reachability of every study control with visible focus styles.
    await page.locator('#state-coding').click();
    await page.evaluate(() => { const b = document.body; b.setAttribute('tabindex', '-1'); b.focus(); });
    const reached = new Set();
    for (let i = 0; i < 40; i++) {
      await page.keyboard.press('Tab');
      const info = await page.evaluate(() => {
        const a = document.activeElement;
        if (!a || a === document.body) return null;
        const cs = getComputedStyle(a);
        return { id: a.id, outline: parseFloat(cs.outlineWidth) || 0, style: cs.outlineStyle };
      });
      if (!info) break;
      assert(info.outline >= 2 || info.style === 'auto', 'focus outline missing on ' + JSON.stringify(info));
      if (info.id) reached.add(info.id);
    }
    await page.evaluate(() => document.body.removeAttribute('tabindex'));
    for (const id of ['state-question-resting', 'state-question-running', 'state-coding', 'state-goal', 'sheet-toggle', 'hold-toggle']) {
      assert(reached.has(id), 'Tab never reached ' + id);
    }

    // Narrow viewport keeps all three options in one column without horizontal overflow.
    await page.setViewportSize({ width: 390, height: 900 });
    await page.waitForTimeout(200);
    const narrow = await page.evaluate(() => {
      const opts = Array.from(document.querySelectorAll('.option')).map(o => o.getBoundingClientRect());
      return {
        overflow: document.documentElement.scrollWidth > innerWidth,
        stacked: opts.every((r, i) => i === 0 || r.top >= opts[i - 1].bottom - 1),
        phonesFit: Array.from(document.querySelectorAll('.phone')).every(p => p.getBoundingClientRect().right <= innerWidth + 1),
      };
    });
    assert.equal(narrow.overflow, false);
    assert.equal(narrow.stacked, true);
    assert.equal(narrow.phonesFit, true);

    // Reduced motion context still toggles correctly.
    const reduced = await browser.newPage({ viewport: { width: 390, height: 900 }, reducedMotion: 'reduce' });
    await reduced.goto(url);
    await reduced.locator('#state-question-running').click();
    assert.deepEqual(await reduced.locator('.phone').evaluateAll(ps => ps.map(p => p.getAttribute('data-state'))), ['question-running', 'question-running', 'question-running']);
    await reduced.close();

    assert.deepEqual(errors, []);
    for (const r of requests) assert(r.startsWith('file:'), 'unexpected request ' + r);
    console.log(`Study checks passed: ${combos} state/sheet/hold combinations across 3 options, keyboard controls, 390 px layout, reduced motion, local-only requests`);
    console.log('Scratch screenshots: set MOBILE_STUDY_SHOTS=<dir> to write 1280 px and 390 px views');
    if (process.env.MOBILE_STUDY_SHOTS) {
      await page.setViewportSize({ width: 1280, height: 1100 });
      await page.waitForTimeout(200);
      await page.screenshot({ path: path.join(process.env.MOBILE_STUDY_SHOTS, 'mobile-study-1280.png'), fullPage: true });
      await page.setViewportSize({ width: 390, height: 900 });
      await page.waitForTimeout(200);
      await page.screenshot({ path: path.join(process.env.MOBILE_STUDY_SHOTS, 'mobile-study-390.png'), fullPage: true });
    }
    await page.close();
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
