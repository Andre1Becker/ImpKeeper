// Chromium fixture run via Playwright (headless).
const { chromium } = require("./web/node_modules/playwright-core");
const path = require("path");
const fs = require("fs");

const URL = process.argv[2] || "http://127.0.0.1:18765/index.html?autorun=1&host=chromium";
const OUT = process.argv[3] || path.join(__dirname, "reports", "chromium.json");
const executables = [
  process.env.CHROME_PATH,
  "/home/andre/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome",
  "/usr/bin/chromium",
].filter(Boolean);

async function main() {
  let browser = null;
  let lastErr = null;
  for (const executablePath of executables) {
    try {
      browser = await chromium.launch({ executablePath, headless: true, args: ["--no-sandbox"] });
      break;
    } catch (err) {
      lastErr = err;
    }
  }
  if (!browser) throw lastErr || new Error("no chromium executable found");
  const page = await browser.newPage({ viewport: { width: 1440, height: 1000 } });
  const consoleErrors = [];
  page.on("pageerror", (e) => { consoleErrors.push(String(e)); console.log("PAGEERROR", e && e.stack ? e.stack : String(e)); });
  page.on("console", (m) => { if (m.type() === "error") { consoleErrors.push(m.text()); console.log("CONSOLEERROR", m.text()); } });
  page.on("response", (r) => { if (r.status() >= 400) console.log("HTTP", r.status(), r.url()); });
  page.on("requestfailed", (r) => console.log("REQFAILED", r.url(), r.failure() && r.failure().errorText));
  await page.goto(URL, { waitUntil: "load", timeout: 30000 });
  try {
    await page.waitForFunction(() => window.__RESULTS__ && window.__RESULTS__.metrics, null, { timeout: 60000 });
  } catch (err) {
    console.log("STATUS:", await page.evaluate(() => document.getElementById("status")?.textContent));
    console.log("TITLE:", await page.title());
    console.log("ERRORS:", JSON.stringify(consoleErrors));
    await browser.close();
    throw err;
  }
  const results = await page.evaluate(() => window.__RESULTS__);
  results.console_errors = consoleErrors;
  fs.mkdirSync(path.dirname(OUT), { recursive: true });
  fs.writeFileSync(OUT, JSON.stringify(results, null, 2));
  console.log(JSON.stringify({ host: results.host, user_agent: results.user_agent, console_errors: consoleErrors }));
  await browser.close();
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
