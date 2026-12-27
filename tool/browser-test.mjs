// The page in real browsers: it opens, the main flow works, nothing reaches the
// console, and axe finds no accessibility problem in either color scheme.
// page-test.mjs covers the protocol in depth, on a DOM that cannot render.
import fs from "node:fs";
import { AxeBuilder } from "@axe-core/playwright";
import { chromium, devices, webkit } from "playwright";
import { requirement, serve } from "./serve.mjs";

const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

function fill(dir) {
  fs.mkdirSync(`${dir}/alpha`);
  fs.writeFileSync(`${dir}/alpha/inner.txt`, "inside alpha\n");
  for (let i = 0; i < 60; i++) fs.writeFileSync(`${dir}/z${i}.txt`, ""); // enough to scroll
  fs.writeFileSync(`${dir}/${"long-name-".repeat(12)}.txt`, `inside long ${"x".repeat(400)}\n`);
}

async function accessible(page) {
  const { violations } = await new AxeBuilder({ page }).withTags(WCAG).analyze();
  return violations.flatMap((v) => [
    `${v.id} (${v.impact}): ${v.help}`,
    ...v.nodes.slice(0, 3).map((n) => `    ${n.html.slice(0, 140)}`),
  ]);
}

/** Runs `check` in light and in dark, one after the other: all views share the server's cursor. */
async function inBothSchemes(engine, device, check) {
  const problems = [];
  const browser = await engine.launch();
  for (const colorScheme of ["light", "dark"]) {
    const page = await (await browser.newContext({ ...device, colorScheme })).newPage();
    const report = (what) => problems.push(`${colorScheme} ${what}`);
    page.setDefaultTimeout(5000);
    page.on("console", (m) => m.type() === "error" && report(`console: ${m.text()}`));
    page.on("pageerror", (e) => report(`exception: ${e.message}`));
    // every step waits for what it needs, and fails by timing out
    await check(page, report).catch((e) => report(`flow: ${e.message.split("\n").slice(0, 4).join(" ")}`));
    await page.close();
  }
  await browser.close();
  return problems;
}

async function desktop(origin, page, report) {
  await page.goto(origin);
  await page.getByText("alpha/", { exact: true }).click();
  await page.locator("#tree").getByText("inner.txt", { exact: true }).click();
  await page.locator("#text").getByText("inside alpha").waitFor();
  await page.locator("#tree").getByText("alpha/", { exact: true }).click(); // fold it again for the next visit
  (await accessible(page)).forEach(report);
}

async function phone(origin, page, report) {
  const wide = page.viewportSize().width;
  const fills = async (what, other) => {
    const box = await page.locator(what).boundingBox();
    if (box?.x !== 0 || box.width !== wide) report(`${what} does not fill the width of ${wide}: ${JSON.stringify(box)}`);
    if (await page.locator(other).isVisible()) report(`${other} is still there beside ${what}`);
    // Only what is not inside something that scrolls or clips by itself.
    const over = await page.evaluate(() =>
      [document.documentElement, document.body, ...document.querySelectorAll(".nav, .nav > *, #scroll > *")]
        .filter((e) => e.checkVisibility())
        .filter((e) => e.getBoundingClientRect().right > innerWidth || e.getBoundingClientRect().left < 0 || (e.matches("html, body, .nav") && e.scrollWidth > innerWidth))
        .map((e) => e.outerHTML.slice(0, 80)),
    );
    over.forEach((e) => report(`with ${what}, off the screen: ${e}`));
    (await accessible(page)).forEach(report);
  };

  await page.goto(origin);
  const file = page.locator("#tree").getByText("long-name-");
  await file.waitFor();
  await fills("#tree", "#viewer");

  await file.tap();
  await page.locator("#text").getByText("inside long").waitFor();
  await fills("#viewer", "#tree");
  if (!(await page.locator("#vbody").evaluate((e) => e.scrollWidth > e.clientWidth))) report("a long line does not scroll");

  await page.locator("#vclose").tap();
  await file.waitFor();
}

// A server each: which file is open is shared state.
await Promise.all([
  serve(fill, (origin) =>
    requirement("web.on-a-desktop", () => inBothSchemes(chromium, {}, (page, report) => desktop(origin, page, report)))),
  serve(fill, (origin) =>
    requirement("web.on-a-phone", () => inBothSchemes(webkit, devices["iPhone 15"], (page, report) => phone(origin, page, report)))),
]);
