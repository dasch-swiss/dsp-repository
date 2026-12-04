import type { Page, TestInfo } from "@playwright/test";
import { compoundViewerSnapshot, STYLESHEETS } from "./support/markup";
import { expect, test } from "./support/test";

// Left/Right turn the compound viewer's chapter or page, with `cpe.js` and DataStar running. The
// fixture project serves no `contents` reader, so each page is a `compound_viewer` snapshot,
// served from a same-origin URL: a `setContent` page has an opaque origin, from which the module
// script and the fragment requests would be cross-origin. The fragment requests are intercepted
// and recorded by their `page=` member id.

const FIXTURE = "/cpe/incunabula/_fixture-contents-keys";

// Relative URLs, so the stylesheets and scripts come from the project's `_static/`.
function pageMarkup(article: string): string {
  const links = STYLESHEETS.map(
    (name) => `<link rel="stylesheet" href="_static/cpe/${name}.css">`,
  ).join("");
  return `<!DOCTYPE html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">${links}
<script defer src="_static/cpe/cpe.js"></script><script type="module" src="_static/datastar.js"></script></head>
<body><div class="shell"><main class="shell__main" id="main" tabindex="-1">${article}</main></div></body></html>`;
}

// A DataStar answer that swaps the reader for `article`; one `data:` line holds one line of markup.
function swapTo(article: string): string {
  expect(article, "the snapshot is one line").not.toContain("\n");
  return `event: datastar-patch-elements\ndata: elements ${article}\n\n`;
}

// Serves the snapshot `name` and returns the member ids the fragment requests ask for, in order.
// `answer` is the fragment response's body; an empty stream changes nothing on the page.
async function serve(
  page: Page,
  testInfo: TestInfo,
  name: string,
  answer = "",
): Promise<string[]> {
  const requested: string[] = [];
  await page.route(`**${FIXTURE}`, (route) =>
    route.fulfill({
      contentType: "text/html",
      body: pageMarkup(compoundViewerSnapshot(name)),
    }),
  );
  await page.route(/\/_compound\?/, (route) => {
    requested.push(
      new URL(route.request().url()).searchParams.get("page") ?? "",
    );
    return route.fulfill({ contentType: "text/event-stream", body: answer });
  });
  const loaded: string[] = [];
  page.on("response", (response) => {
    if (response.ok() && response.url().endsWith(".css")) {
      loaded.push(response.url());
    }
  });
  await page.goto(FIXTURE);
  // Without the stylesheets and the snapshot's article, every check below means nothing.
  await expect(page.locator("#compound-viewer")).toBeVisible();
  expect(loaded).toHaveLength(STYLESHEETS.length);
  if (testInfo.project.name !== "chromium-nojs") {
    // The article's `data-init` has run, so DataStar has bound its handlers.
    await page.waitForFunction(
      () =>
        "__cpeReaderUrl" in window &&
        typeof (window as Window & { cpe?: { pageKey?: unknown } }).cpe
          ?.pageKey === "function",
    );
  }
  return requested;
}

// For a refused key, pressed before a positive one: `requested` equals `expected`, and still does
// a frame later, so a refused key's request that lands after the positive one fails too.
async function expectSettled(
  page: Page,
  requested: string[],
  expected: string[],
): Promise<void> {
  await expect.poll(() => requested).toEqual(expected);
  await page.evaluate(
    () => new Promise((resolve) => requestAnimationFrame(resolve)),
  );
  expect(requested).toEqual(expected);
}

function skipWithoutScript(testInfo: TestInfo): void {
  test.skip(
    testInfo.project.name === "chromium-nojs",
    "The arrow keys and the swap need script.",
  );
}

// Runs in both projects, so `chromium-nojs` fails, rather than skips, when the page is missing.
test("the head pager's steps carry the main pager's hrefs", async ({
  page,
}, testInfo) => {
  await serve(page, testInfo, "middle_member");
  const head = page.locator(".pg--head a.pg__step");
  const main = page.locator("nav.pg a.pg__step");
  await expect(head).toHaveCount(2);
  for (const i of [0, 1]) {
    expect(await head.nth(i).getAttribute("href")).toBe(
      await main.nth(i).getAttribute("href"),
    );
  }
  await expect(page.locator(".pg--head .pg__count")).toHaveText("07 / 13");
});

test.describe("contents layout, a middle chapter", () => {
  // The empty answer leaves the page as it is, so both keys act from chapter 7.
  test("ArrowRight turns to the next chapter and ArrowLeft to the previous", async ({
    page,
  }, testInfo) => {
    skipWithoutScript(testInfo);
    const requested = await serve(page, testInfo, "middle_member");
    await page.locator(".cv-member__title a").focus();
    await page.keyboard.press("ArrowRight");
    await expect.poll(() => requested).toEqual(["SCH_008"]);
    await page.keyboard.press("ArrowLeft");
    await expect.poll(() => requested).toEqual(["SCH_008", "SCH_006"]);
  });

  test("Shift+Arrow turns nothing", async ({ page }, testInfo) => {
    skipWithoutScript(testInfo);
    const requested = await serve(page, testInfo, "middle_member");
    await page.locator(".cv-member__title a").focus();
    await page.keyboard.press("Shift+ArrowRight");
    await page.keyboard.press("Shift+ArrowLeft");
    await page.keyboard.press("ArrowRight");
    await expectSettled(page, requested, ["SCH_008"]);
  });

  test("an arrow in an input turns nothing", async ({ page }, testInfo) => {
    skipWithoutScript(testInfo);
    const requested = await serve(page, testInfo, "middle_member");
    await page.locator(".cv-member__props").evaluate((el) => {
      el.insertAdjacentHTML(
        "beforeend",
        '<input id="field" aria-label="Field" value="text">',
      );
    });
    await page.locator("#field").focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowLeft");
    await page.locator(".cv-member__title a").focus();
    await page.keyboard.press("ArrowRight");
    await expectSettled(page, requested, ["SCH_008"]);
  });

  test("a click on the head pager's Next asks for what the main pager's does", async ({
    page,
  }, testInfo) => {
    skipWithoutScript(testInfo);
    const requested = await serve(page, testInfo, "middle_member");
    await page.locator(".pg--head a[aria-label=Next]").click();
    await expect.poll(() => requested).toEqual(["SCH_008"]);
    await page.locator("nav.pg a[rel=next]").click();
    await expect.poll(() => requested).toEqual(["SCH_008", "SCH_008"]);
  });

  test("at 320px an arrow on a link of the opened rail disclosure turns the chapter, which closes it", async ({
    page,
  }, testInfo) => {
    skipWithoutScript(testInfo);
    await page.setViewportSize({ width: 320, height: 900 });
    const requested = await serve(
      page,
      testInfo,
      "middle_member",
      swapTo(compoundViewerSnapshot("last_member")),
    );
    const disclosure = page.locator(".cv-toc__disclosure");
    await page.locator(".cv-toc__toggle").click();
    await expect(disclosure).toHaveAttribute("open", "");
    const link = page.locator(".cv-toc__link").first();
    await expect(link).toBeVisible();
    await link.focus();
    await page.keyboard.press("ArrowRight");
    await expect.poll(() => requested).toEqual(["SCH_008"]);
    await expect(page.locator(".cv-toc__now")).toContainText("13");
    await expect(disclosure).not.toHaveAttribute("open");
    await expect(page.locator(".cv-toc__list")).toBeHidden();
  });

  test("an arrow on a link of the collapsed index turns the chapter", async ({
    page,
  }, testInfo) => {
    skipWithoutScript(testInfo);
    const requested = await serve(page, testInfo, "contents_collapsed");
    await page.locator(".cv-index summary").click();
    const link = page.locator(".cv-index .cv-toc__link").first();
    await expect(link).toBeVisible();
    await link.focus();
    await page.keyboard.press("ArrowRight");
    await expect.poll(() => requested).toEqual(["SCH_008"]);
  });
});

test.describe("pages layout", () => {
  test("an arrow on the picker's summary turns nothing", async ({
    page,
  }, testInfo) => {
    skipWithoutScript(testInfo);
    // The snapshot is on the last of three pages, so only ArrowLeft has a page to turn to. The
    // press from the article is the positive control.
    const requested = await serve(page, testInfo, "pages_picker_numbered");
    await page.locator(".pk__summary").focus();
    await page.keyboard.press("ArrowLeft");
    await page.locator("#compound-viewer").focus();
    await page.keyboard.press("ArrowLeft");
    await expectSettled(page, requested, ["P_002"]);
  });

  test("the keycaps hide while the picker holds focus", async ({
    page,
  }, testInfo) => {
    skipWithoutScript(testInfo);
    await serve(page, testInfo, "pages_picker_numbered");
    const key = page.locator(".pg__key").first();
    await page.locator(".pk__summary").focus();
    await expect(key).toBeHidden();
    await page.locator("#compound-viewer").focus();
    await expect(key).toBeVisible();
  });

  test("an arrow with focus on a rail link turns the page", async ({
    page,
  }, testInfo) => {
    skipWithoutScript(testInfo);
    await page.setViewportSize({ width: 1280, height: 900 });
    const requested = await serve(page, testInfo, "pages_rail");
    await page.locator(".cv-toc__link").first().focus();
    await page.keyboard.press("ArrowRight");
    await expect.poll(() => requested).toEqual(["P_003"]);
  });
});

for (const name of ["middle_member", "pages_off"]) {
  test(`${name}: the keycaps show only while the reader holds focus`, async ({
    page,
  }, testInfo) => {
    skipWithoutScript(testInfo);
    await serve(page, testInfo, name);
    expect(
      await page.evaluate(() => matchMedia("(pointer: fine)").matches),
      "the keycaps are for a fine pointer",
    ).toBe(true);
    const key = page.locator(".pg__key").first();
    await expect(key).toBeHidden();
    await page.locator("#compound-viewer").focus();
    await expect(key).toBeVisible();
    await page.locator("#compound-viewer").blur();
    await expect(key).toBeHidden();
  });
}
