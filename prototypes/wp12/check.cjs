// NODE_PATH=<directory containing playwright> node prototypes/wp12/check.cjs
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const { pathToFileURL } = require('node:url');
const url = pathToFileURL(`${__dirname}/index.html`).href;

// Calculate actual text contrast on opaque CSS surfaces; not an AT audit.
function audit() {
  const luminance = rgb => rgb.match(/\d+/g).slice(0,3).reduce((sum, component, i) => {
    const n = Number(component) / 255;
    return sum + [0.2126,0.7152,0.0722][i] * (n <= 0.04045 ? n / 12.92 : ((n + 0.055) / 1.055) ** 2.4);
  }, 0);
  let min = Infinity;
  for (const el of document.querySelectorAll('body *')) {
    if (!el.getClientRects().length || !Array.from(el.childNodes).some(n => n.nodeType === 3 && n.textContent.trim())) continue;
    let bg = el;
    while (getComputedStyle(bg).backgroundColor === 'rgba(0, 0, 0, 0)') bg = bg.parentElement;
    const a = luminance(getComputedStyle(el).color), b = luminance(getComputedStyle(bg).backgroundColor);
    const contrast = (Math.max(a,b)+0.05)/(Math.min(a,b)+0.05);
    if (contrast < 4.5) throw Error(`${el.outerHTML.slice(0,90)} contrast: ${contrast}`);
    min = Math.min(min, contrast);
  }
  if (!Number.isFinite(min) || document.documentElement.scrollWidth > innerWidth) throw Error('Empty or overflowing page');
  return min;
}

async function run(browser, layout, theme) {
  const page = await browser.newPage({colorScheme: theme, reducedMotion: theme === 'dark' ? 'reduce' : 'no-preference'});
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('request', r => { if (!r.url().startsWith('file:')) errors.push(r.url()); });
  page.setDefaultTimeout(3000);
  await page.goto(`${url}?variant=${layout}`);
  const at = id => page.locator('#' + id);
  const text = id => at(id).innerText();
  async function press(id) {
    for (let i = 0; i < 32; i++) {
      if (await at(id).evaluate(el => el === document.activeElement)) {
        assert(await at(id).evaluate(el => parseFloat(getComputedStyle(el).outlineWidth) >= 2), id);
        await page.keyboard.press('Enter');
        return;
      }
      await page.keyboard.press('Tab');
    }
    assert.fail(`Cannot reach ${id}`);
  }
  assert.equal(await at(layout).getAttribute('aria-pressed'), 'true');
  assert.equal(await text('project'), 'Tidepool');
  const measurements = [];
  const measure = async () => measurements.push(await page.evaluate(audit));
  await measure();
  await press('question');
  await page.evaluate(() => {
    window.notices = [];
    new MutationObserver(() => notices.push(document.querySelector('[role=status]').textContent))
      .observe(document.querySelector('[role=status]'), {childList:true, subtree:true});
  });
  await press('ask');
  if (theme === 'light') {
    await page.waitForFunction(() => document.querySelector('#answer').textContent.length > 0);
    assert(!/seconds\.$/.test(await text('answer')));
  }
  await page.waitForFunction(() => document.querySelector('#answer').textContent.endsWith('seconds.'));
  assert.deepEqual(await page.evaluate(() => notices), ['Answer started', 'Answer complete']);
  await press('activity');
  assert.match(await text('events'), /config.js/);
  await measure();
  await press('coding');
  if (layout === 'focus') await press('inspect');
  assert.match(await text('diff'), /30/);
  await press('testFile');
  assert.match(await text('diff'), /expect/);
  await press('review');
  assert.equal(await text('state'), 'Pending approval');
  await measure();
  await page.keyboard.press('Escape');
  assert.equal(await text('state'), 'Pending approval');
  await press('review'); await press('deny');
  assert.equal(await text('state'), 'Denied');
  await press(layout === 'focus' ? 'control' : 'focus');
  assert.equal(await text('state'), 'Denied');
  await press(layout); await press('reset');
  await press('review'); await press('approve');
  assert.equal(await text('state'), 'Edit simulated');
  await press('goal');
  if (layout === 'focus') await press('inspect');
  assert(await at('verify').isDisabled());
  assert.match(await text('agents'), /Blocked/);
  await press('builder'); await press('finish');
  assert(await at('verify').isEnabled());
  await press('verify'); assert.equal(await text('state'), 'Goal complete');
  await press('reset');
  assert(await at('verify').isDisabled());
  await measure();
  await press(layout === 'focus' ? 'control' : 'focus');
  assert(await at('verify').isDisabled());
  await press(layout);
  for (const width of [640, 320]) {
    await page.setViewportSize({width, height:600});
    for (const id of ['question','goal','coding']) {
      await at(id).click();
      if (layout === 'focus') await at('inspect').click();
      await measure();
    }
    await at('reset').click();
    await at('review').click();
    await measure();
    await at('close').click();
    assert.equal(await text('state'), 'Pending approval');
  }
  await page.setViewportSize({width:1280, height:800});
  await page.evaluate(() => document.documentElement.style.zoom = '200%');
  await measure();
  await at('question').click();
  await at('ask').click();
  await at(layout === 'focus' ? 'control' : 'focus').click();
  await page.waitForFunction(() => document.querySelector('#state').textContent === 'Answered');
  assert.match(await text('answer'), /60 seconds\.$/);
  console.log('Minimum contrast', Math.min(...measurements).toFixed(2));
  await page.clock.install();
  await at('ask').click();
  await at('reset').click();
  await page.clock.runFor(1500);
  assert.equal(await text('answer'), '');
  assert.equal(await text('state'), 'Ready');
  assert.equal(await text('project'), 'Tidepool');
  assert.deepEqual(errors, []);
  console.log(layout, theme, 'question, coding, goal passed');
  await page.close();
}
async function checkNavigation(browser) {
  const server = require('node:http').createServer((req, res) => {
    const name = req.url.split('?')[0].slice(1);
    const mime = new Map([['index.html','text/html'],['workspace.js','text/javascript'],['workspace.css','text/css']]);
    if (!mime.has(name)) return res.writeHead(404).end();
    res.setHeader('Content-Type', mime.get(name));
    require('node:fs').createReadStream(`${__dirname}/${name}`).pipe(res);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  try {
    for (const entry of [url, `http://127.0.0.1:${server.address().port}/index.html`]) {
      const page = await browser.newPage();
      await page.goto(entry);
      await page.click('#control');
      await page.click('#goal');
      const result = [];
      for (const width of [1280, 360]) {
        await page.setViewportSize({width, height:720});
        await page.focus('#reset');
        await page.keyboard.press('Tab');
        result.push(await page.evaluate(() => document.activeElement.id));
      }
      await page.reload();
      result.push(await page.locator('nav [aria-pressed=true]').getAttribute('id'));
      result.push(await page.locator('footer [aria-pressed=true]').getAttribute('id'));
      assert.deepEqual(result, ['builder','builder','goal','control']);
      await page.close();
    }
  } finally { server.close(); }
}
(async () => {
  const browser = await chromium.launch({executablePath: process.env.CHROMIUM || '/usr/bin/chromium'});
  try {
    await checkNavigation(browser);
    for (const theme of ['light','dark']) for (const layout of ['focus','workbench','control']) await run(browser, layout, theme);
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
