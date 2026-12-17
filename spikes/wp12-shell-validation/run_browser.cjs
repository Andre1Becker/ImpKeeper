#!/usr/bin/env node
'use strict';

const fs = require('fs');
const { chromium } = require('playwright-core');

const [url, outFile, timeoutArg] = process.argv.slice(2);
const timeout = Number(timeoutArg || 180000);

(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || '/usr/bin/chromium',
    headless: true,
    args: ['--no-sandbox'],
  });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const pageErrors = [];
  const consoleErrors = [];
  page.on('pageerror', (error) => pageErrors.push(String(error)));
  page.on('console', (message) => {
    if (message.type() === 'error') consoleErrors.push(message.text());
  });
  if (process.env.REDUCED === '1') {
    await page.emulateMedia({ reducedMotion: 'reduce' });
  }
  await page.goto(url, { waitUntil: 'load' });
  await page.waitForFunction(() => window.__SPIKE_REPORT__ !== undefined, null, { timeout });
  const report = await page.evaluate(() => window.__SPIKE_REPORT__);
  report.pageErrors = pageErrors;
  report.consoleErrors = consoleErrors;
  fs.writeFileSync(outFile, JSON.stringify(report, null, 2));
  await browser.close();
  console.log(JSON.stringify({ outFile, pageErrors: pageErrors.length, consoleErrors: consoleErrors.length }));
})().catch((error) => {
  console.error('BROWSER_RUN_FAILED', error.stack || error.message);
  process.exit(1);
});
