import type { Locator, Page } from "@playwright/test";
import { expect, test } from "./support/test";

// The page title's size and hyphenation: a narrative's `h1` and a plain record's `.record__title`
// (a record head outside a reader, as `resource_detail` renders it). The fixture project has no
// title long enough to overflow a phone's column, so the page is built here, inside the shell
// `cpe-web`'s `page.rs` renders; keep the two in step. No script runs; layout needs none.

// CPE's stylesheets, in the order `document_head` links them.
const STYLESHEETS = [
  "tokens",
  "shell",
  "editorial",
  "record",
  "grid",
  "media",
  "incunabula",
];

const TITLE = "Alice's Adventures in Wonderland";

function pageMarkup(baseURL: string): string {
  const links = STYLESHEETS.map(
    (name) =>
      `<link rel="stylesheet" href="${baseURL}/cpe/incunabula/_static/cpe/${name}.css">`,
  ).join("");
  return `<!DOCTYPE html>
<html lang="en" data-direction="edition" data-accent="ochre" data-bg="tint" data-pick="newsreader" data-narr="text" data-narr-side="end">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">${links}</head>
<body><div class="shell"><main class="shell__main" id="main" tabindex="-1">
<article class="editorial page"><div class="narr"><header class="editorial__head"><h1>${TITLE}</h1></header>
<div class="prose editorial__intro"><p class="editorial__lede"><em>Down the rabbit hole.</em></p></div></div></article>
<article class="record page"><header class="record__head"><div class="record__class"><p class="eyebrow">Book</p>
<span class="record__id">b1</span></div><h1 class="record__title">${TITLE}</h1></header></article>
</main></div></body></html>`;
}

const HEADINGS = {
  narrative: ".editorial h1",
  record: ".record__title",
};

function fontSize(heading: Locator): Promise<number> {
  return heading.evaluate((el) =>
    Number.parseFloat(getComputedStyle(el).fontSize),
  );
}

// How far the document scrolls sideways, in CSS pixels. Zero or less is no sideways scroll: where the
// vertical scrollbar takes layout space, the content is narrower than the viewport.
function sidewaysScroll(page: Page): Promise<number> {
  return page.evaluate(
    () =>
      document.documentElement.scrollWidth -
      document.documentElement.clientWidth,
  );
}

// How far the widest line box of the heading's text reaches past the heading's right edge, in
// CSS pixels. A word longer than the column, unbroken, sticks out.
function overhang(heading: Locator): Promise<number> {
  return heading.evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    const rects = Array.from(range.getClientRects());
    if (rects.length === 0) {
      throw new Error("the heading has no line boxes");
    }
    const right = el.getBoundingClientRect().right;
    return Math.max(...rects.map((rect) => rect.right - right));
  });
}

test.beforeEach(async ({ page, baseURL }) => {
  expect(baseURL, "the stylesheets come from the running server").toBeTruthy();
  // Unstyled, a heading has the user agent's size and nothing overflows: the checks below would
  // pass or fail on a page whose stylesheets did not load.
  const loaded: string[] = [];
  page.on("response", (response) => {
    if (response.ok() && response.url().endsWith(".css")) {
      loaded.push(response.url());
    }
  });
  await page.setContent(pageMarkup(baseURL ?? ""));
  expect(loaded).toHaveLength(STYLESHEETS.length);
  // Line boxes measured in the fallback face would not be the title's.
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
});

for (const [name, selector] of Object.entries(HEADINGS)) {
  test(`at 320px the ${name} title is about 36px, hyphenates and stays in its column`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 320, height: 900 });
    const heading = page.locator(selector);
    expect(await fontSize(heading)).toBeCloseTo(36, 0);
    // Whether a break carries a hyphen cannot be read from script; the computed value is what
    // pins hyphenation.
    expect(await heading.evaluate((el) => getComputedStyle(el).hyphens)).toBe(
      "auto",
    );
    expect(await overhang(heading)).toBeLessThanOrEqual(0.5);
    expect(await sidewaysScroll(page)).toBeLessThanOrEqual(0);
  });

  // Between the two ends the size follows the viewport width.
  test(`at 480px the ${name} title is about 48px`, async ({ page }) => {
    await page.setViewportSize({ width: 480, height: 900 });
    expect(await fontSize(page.locator(selector))).toBeCloseTo(48, 0);
  });

  test(`at 1280px the ${name} title is 60px`, async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    expect(await fontSize(page.locator(selector))).toBeCloseTo(60, 0);
  });
}
