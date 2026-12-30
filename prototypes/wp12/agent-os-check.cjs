// Local, offline smoke check for the WP12 study. No application services required.
const { chromium } = require("playwright");
const { pathToFileURL } = require("node:url");
const path = require("node:path");
const assert = require("node:assert/strict");
(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || "/usr/bin/chromium",
  });
  try {
    const p = await browser.newPage();
    p.setDefaultTimeout(2300);
    const errors = [];
    const url = pathToFileURL(path.join(__dirname, "agent-os.html")).href;
    p.on("pageerror", (e) => errors.push(e.message));
    p.on("request", (r) => {
      if (!r.url().startsWith("file:")) errors.push(r.url());
    });
    p.on("requestfailed", (r) => errors.push(r.url()));
    const click = (s) => p.locator(s).first().click();
    const btn = (s) =>
      p.getByRole("button", { name: s, exact: true }).first().click();
    const nav = async (n) => {
      if (p.viewportSize().width < 851) {
        await click(".smallNav");
        await click(`dialog [data-page="${n}"]`);
      } else await click(`#rail [data-page="${n}"]`);
    };
    const skin = (n) => click(`[data-style="${n}"]`);
    await p.goto(url);
    await p.evaluate(() => document.fonts.ready);
    assert.deepEqual(errors, []);
    const names = await p.locator("#rail [data-page]").allTextContents();
    assert.equal(names.length, 13);
    const pages = await p
      .locator("#rail [data-page]")
      .evaluateAll((nodes) => nodes.map((el) => el.dataset.page));
    let count = 0;
    for (const width of [1440, 390]) {
      await p.setViewportSize({ width, height: 900 });
      for (const style of ["Minimal", "Professional", "Signature"]) {
        await skin(style);
        for (const n of pages) {
          await nav(n);
          const trouble = await p.evaluate(() =>
            [
              document.body,
              ...document.querySelectorAll(
                "main,header,footer,.desk,.thread,.page,.scroll,.atlas",
              ),
            ]
              .filter((e) => e.scrollWidth - e.clientWidth > 2)
              .map((e) => [
                e.className || e.tagName,
                e.scrollWidth - e.clientWidth,
              ]),
          );
          if (trouble.length) errors.push([width, style, n, trouble]);
          if (
            process.env.STUDY_SHOTS &&
            (n === "Home" ||
              (style === "Signature" &&
                ["Studio", "Atlas", "Mission Control"].includes(n)))
          )
            await p.screenshot({
              path: path.join(
                process.env.STUDY_SHOTS,
                `${width}-${style}-${n}.png`,
              ),
            });
          count++;
        }
      }
    }
    console.log(count, "screens", JSON.stringify(errors).slice(0, 320));
    await p.setViewportSize({ width: 1440, height: 900 });
    await nav("Home");
    await p.fill(".quick input", "Check sensor margins");
    await skin("Professional");
    await btn("New task");
    await btn("Start simulation");
    assert.equal(await p.textContent(".headline h1"), "Check sensor margins");
    await btn("Finish plan");
    await p.fill("textarea", "draft");
    await nav("Journal");
    await skin("Minimal");
    assert.equal(await p.inputValue("textarea"), "draft");
    await p.selectOption("header select", "1");
    assert.equal(await p.inputValue("textarea"), "");
    await nav("Mission Control");
    await click(
      'main .line:has-text("Check sensor margins") button:text("Pause")',
    );
    await nav("Inbox");
    await click(
      'main .line:has-text("Check sensor margins") button:text("Resume")',
    );
    await nav("Mission Control");
    await btn("Finish work");
    await btn("Finish review");
    await nav("Inbox");
    await btn("Review change");
    await p.keyboard.press("Escape");
    await btn("Review change");
    await btn("Deny");
    await btn("Review change");
    await btn("Allow once");
    assert.equal(await p.evaluate(() => pending().length), 0);
    await p.keyboard.press("Control+k");
    await p.fill("dialog input", "Check sensor");
    assert.equal(await p.locator(".palette button").count(), 0);
    await p.keyboard.press("Escape");
    await p.selectOption("header select", "0");
    await p.keyboard.press("Control+k");
    await p.fill("dialog input", "Check sensor");
    await p.keyboard.press("Enter");
    assert.equal(await p.inputValue("textarea"), "draft");
    assert.equal(await p.textContent(".headline h1"), "Check sensor margins");
    await nav("Board");
    await click(".ticket");
    await nav("Atlas");
    await click(".planet");
    await click(".pile .item");
    await nav("Settings");
    await click("[data-key=team]");
    await nav("Studio");
    assert.equal(await p.locator(".inspector .ava").count(), 0);
    await btn("Stop all");
    await btn("Stop all projects");
    assert.equal(await p.evaluate(() => nRunning()), 0);
    await btn("Reset");
    assert.equal(await p.evaluate(() => pending().length), 2);
    assert.deepEqual(errors, []);
    console.log(
      "Shared task, draft, project, decisions, search, layout, stop/reset passed",
    );
  } finally {
    await browser.close();
  }
})();
