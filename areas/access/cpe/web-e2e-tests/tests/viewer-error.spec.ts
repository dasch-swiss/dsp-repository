import type { Page, Route } from "@playwright/test";
import { mediaViewerSnapshot, STYLESHEETS } from "./support/markup";
import { expect, test } from "./support/test";

// The record viewer's error state: a failed image shows a message on the stage with Try again,
// the bar's controls hide, and the bar is never clipped. The IIIF host is another origin, which
// `sameOriginOnly` aborts; each test answers it with a route of its own instead.

const MESSAGE = "This image couldn't be loaded.";

/** The served pages with a single-image viewer: a record viewer and a book's pages reader. */
const SERVED = [
  { name: "record viewer", url: "/cpe/incunabula/strips/l-10" },
  {
    name: "pages reader",
    url: "/cpe/incunabula/books/melusine?page=melusine-5",
  },
];

/** No served page has a sequence viewer, so the sequence cases serve `media.rs`'s snapshot. */
const FIXTURE = "/cpe/incunabula/_fixture-viewer-error";

// A 1×1 PNG, the answer to every image request the viewer makes.
const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=",
  "base64",
);
const CORS = { "Access-Control-Allow-Origin": "*" };

type Answer = "ok" | "404" | "abort" | "hold";

/**
 * Answers the IIIF host. `info` answers an image's `info.json`, by a fragment of its URL (the
 * first match) or `"*"`; `thumbs` the strip's thumbnails; anything else gets the PNG. A held
 * `info.json` waits in `held`.
 */
class Iiif {
  info: [string, Answer][] = [["*", "ok"]];
  thumbs: Answer = "ok";
  requested: string[] = [];
  held: Route[] = [];

  async answer(route: Route): Promise<void> {
    const url = route.request().url();
    if (url.endsWith("/info.json")) {
      this.requested.push(url);
      const answer =
        this.info.find(([part]) => part === "*" || url.includes(part))?.[1] ??
        "ok";
      return this.send(route, answer, () =>
        route.fulfill({
          headers: CORS,
          contentType: "application/json",
          body: JSON.stringify({
            "@context": "http://iiif.io/api/image/2/context.json",
            "@id": url.slice(0, -"/info.json".length),
            protocol: "http://iiif.io/api/image",
            width: 1,
            height: 1,
            profile: ["http://iiif.io/api/image/2/level0.json"],
          }),
        }),
      );
    }
    const answer = url.includes("/full/208,") ? this.thumbs : "ok";
    return this.send(route, answer, () =>
      route.fulfill({ headers: CORS, contentType: "image/png", body: PNG }),
    );
  }

  private async send(
    route: Route,
    answer: Answer,
    ok: () => Promise<void>,
  ): Promise<void> {
    if (answer === "hold") {
      this.held.push(route);
    } else if (answer === "abort") {
      await route.abort();
    } else if (answer === "404") {
      await route.fulfill({ status: 404, headers: CORS, body: "Not Found" });
    } else {
      await ok();
    }
  }
}

// A page route takes precedence over `sameOriginOnly`'s context route.
async function routeIiif(page: Page): Promise<Iiif> {
  const iiif = new Iiif();
  await page.route(
    (url) => url.hostname !== "127.0.0.1",
    (route) => iiif.answer(route),
  );
  return iiif;
}

const stage = (page: Page) => ({
  message: page.locator(".rv__fail-msg"),
  detail: page.locator(".rv__fail-detail"),
  box: page.locator(".rv__fail-box"),
  retry: page.getByRole("button", { name: "Try again" }),
  controls: page.locator(".rv__ctrls"),
  canvas: page.locator(".rv__canvas"),
  viewer: page.locator("image-viewer"),
});

/** The bar lies inside the unit, the canvas keeps a height, and Try again, when shown, is inside the canvas. */
async function expectNothingClipped(
  page: Page,
  failed: boolean,
): Promise<void> {
  const unit = await page.locator(".rv-unit").boundingBox();
  const bar = await page.locator(".rv__bar").boundingBox();
  const canvas = await page.locator(".rv__canvas").boundingBox();
  if (!unit || !bar || !canvas)
    throw new Error("the viewer unit is not laid out");
  expect(bar.y, "the bar starts inside the unit").toBeGreaterThanOrEqual(
    unit.y,
  );
  expect(
    bar.y + bar.height,
    "the bar ends inside the unit",
  ).toBeLessThanOrEqual(unit.y + unit.height + 0.5);
  expect(canvas.height, "the canvas keeps a height").toBeGreaterThan(0);
  if (failed) {
    const retry = await stage(page).retry.boundingBox();
    if (!retry) throw new Error("Try again is not laid out");
    expect(retry.y).toBeGreaterThanOrEqual(canvas.y);
    expect(retry.y + retry.height).toBeLessThanOrEqual(
      canvas.y + canvas.height + 0.5,
    );
  }
}

// The sequence snapshot inside a page shell, its scripts by relative URL from the project's
// `_static/`. `viewerFirst` puts the image viewer's module before DataStar's, so an image can fail
// before DataStar binds its listeners (a served page loads DataStar first).
function fixtureMarkup(viewerFirst = false): string {
  const links = STYLESHEETS.map(
    (name) => `<link rel="stylesheet" href="_static/cpe/${name}.css">`,
  ).join("");
  const datastar = `<script type="module" src="_static/datastar.js"></script>`;
  const viewer = `<script type="module" src="_static/image-viewer/image-viewer.js"></script>`;
  const scripts = viewerFirst ? viewer + datastar : datastar + viewer;
  return `<!DOCTYPE html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">${links}
<script defer src="_static/cpe/cpe.js"></script>${scripts}</head>
<body><div class="shell"><main class="shell__main" id="main" tabindex="-1">${mediaViewerSnapshot("sequence_en")}</main></div></body></html>`;
}

async function serveSequence(page: Page, viewerFirst = false): Promise<void> {
  await page.route(`**${FIXTURE}`, (route) =>
    route.fulfill({
      contentType: "text/html",
      body: fixtureMarkup(viewerFirst),
    }),
  );
  await page.goto(FIXTURE);
  await expect(page.locator(".rv-unit")).toBeVisible();
}

for (const served of SERVED) {
  test(`${served.name}: a 404 shows the message, and Try again reopens the image`, async ({
    page,
  }) => {
    const iiif = await routeIiif(page);
    iiif.info = [["*", "404"]];
    const s = stage(page);
    await page.goto(served.url);

    await expect(s.message).toHaveText(MESSAGE);
    await expect(s.detail).toHaveText("HTTP 404");
    await expect(s.controls).toBeHidden();
    await expectNothingClipped(page, true);
    await s.canvas.focus();
    await page.keyboard.press("Tab");
    await expect(s.retry, "Tab from the stage reaches Try again").toBeFocused();

    iiif.info = [["*", "ok"]];
    iiif.requested = [];
    await s.retry.click();
    await expect
      .poll(() => iiif.requested.length, "Try again requests the image again")
      .toBeGreaterThan(0);
    await expect(s.box).toBeHidden();
    await expect(s.message).toHaveText("");
    await expect(s.controls).toBeVisible();
    await expect(s.viewer).not.toHaveAttribute("data-iv-error");
    await expect(
      s.canvas,
      "focus is not lost when the button hides",
    ).toBeFocused();
  });

  test(`${served.name}: an aborted request shows the message without a status`, async ({
    page,
  }) => {
    const iiif = await routeIiif(page);
    iiif.info = [["*", "abort"]];
    const s = stage(page);
    await page.goto(served.url);

    await expect(s.message).toHaveText(MESSAGE);
    await expect(s.retry).toBeVisible();
    await expect(s.detail).toHaveText("");
    await expect(s.controls).toBeHidden();
  });
}

test("a repeated failure fills the status again, and a later retry succeeds", async ({
  page,
}) => {
  const iiif = await routeIiif(page);
  iiif.info = [["*", "404"]];
  const s = stage(page);
  await page.goto(SERVED[0].url);
  await expect(s.message).toHaveText(MESSAGE);

  // Counts the times the status region is filled from here on.
  await s.message.evaluate((el) => {
    const w = window as Window & { __filled?: number };
    w.__filled = 0;
    new MutationObserver(() => {
      if (el.textContent) w.__filled = (w.__filled ?? 0) + 1;
    }).observe(el, { childList: true, characterData: true, subtree: true });
  });
  iiif.requested = [];
  await s.retry.click();
  await expect
    .poll(() => iiif.requested.length, "Try again requests the image again")
    .toBeGreaterThan(0);
  await expect
    .poll(() =>
      page.evaluate(() => (window as Window & { __filled?: number }).__filled),
    )
    .toBe(1);
  await expect(s.message).toHaveText(MESSAGE);

  iiif.info = [["*", "ok"]];
  await s.retry.click();
  await expect(s.box).toBeHidden();
  await expect(s.controls).toBeVisible();
});

test("an image that failed before DataStar bound its listener still shows the message", async ({
  page,
}) => {
  const iiif = await routeIiif(page);
  iiif.info = [["*", "404"]];
  // DataStar loads only once the image viewer has marked its failure.
  await page.route("**/_static/datastar.js", async (route) => {
    try {
      await page.waitForFunction(() =>
        document.querySelector("image-viewer")?.hasAttribute("data-iv-error"),
      );
    } finally {
      await route.continue();
    }
  });
  await serveSequence(page, true);
  const s = stage(page);

  await expect(s.message).toHaveText(MESSAGE);
  await expect(s.detail).toHaveText("HTTP 404");
  await expect(s.controls).toBeHidden();
});

test.describe("a sequence viewer", () => {
  test("Try again on a failed second image reopens the second image", async ({
    page,
  }) => {
    const iiif = await routeIiif(page);
    iiif.info = [
      ["b.jpx", "404"],
      ["*", "ok"],
    ];
    const s = stage(page);
    await serveSequence(page);
    await expect(s.controls).toBeVisible();

    await page.getByRole("link", { name: "Next image" }).click();
    await expect(s.message).toHaveText(MESSAGE);

    iiif.info = [["*", "ok"]];
    iiif.requested = [];
    await s.retry.click();
    await expect(s.box).toBeHidden();
    await expect(s.viewer).not.toHaveAttribute("data-iv-error");
    await expect
      .poll(() => iiif.requested.at(-1), "the last image opened is the second")
      .toContain("b.jpx/info.json");
    await expect(page.locator(".pg__count")).toHaveText("2 / 3");
    expect(
      iiif.requested.filter((url) => url.includes("a.jpx")),
      "the retry does not open the first image on its way",
    ).toEqual([]);
  });

  test("paging from a failed image to one that loads clears the error", async ({
    page,
  }) => {
    const iiif = await routeIiif(page);
    iiif.info = [
      ["b.jpx", "404"],
      ["*", "ok"],
    ];
    const s = stage(page);
    await serveSequence(page);
    await expect(s.controls).toBeVisible();

    await page.getByRole("link", { name: "Next image" }).click();
    await expect(s.message).toHaveText(MESSAGE);
    await expect(s.controls).toBeHidden();

    await page.getByRole("link", { name: "Next image" }).click();
    await expect(s.box).toBeHidden();
    await expect(s.message).toHaveText("");
    await expect(s.controls).toBeVisible();
    await expect(page.locator(".pg__count")).toHaveText("3 / 3");
  });

  test("the pager's links name the image a modified click opens, also after paging", async ({
    page,
    context,
  }) => {
    await routeIiif(page);
    await serveSequence(page);
    const next = page.getByRole("link", { name: "Next image" });
    const count = page.locator(".pg__count");
    await expect(next).toHaveAttribute("href", /[?&]img=2#/);

    await next.click();
    await expect(count).toHaveText("2 / 3");
    await expect(next).toHaveAttribute("href", /[?&]img=3#/);
    await expect(
      page.getByRole("link", { name: "Previous image" }),
    ).toHaveAttribute("href", /[?&]img=1#/);

    const [opened] = await Promise.all([
      context.waitForEvent("page", { timeout: 5000 }),
      next.click({ modifiers: ["ControlOrMeta"] }),
    ]);
    await expect(opened).toHaveURL(/[?&]img=3#/);
    await expect(count).toHaveText("2 / 3");
  });

  test("a failed thumbnail is a no-image tile and keeps its name", async ({
    page,
  }) => {
    const iiif = await routeIiif(page);
    iiif.thumbs = "404";
    await serveSequence(page);

    const thumb = page.getByRole("link", { name: "plate 2 of 3" });
    await expect(thumb).toHaveClass(/is-failed/);
    await expect(thumb.locator(".em-thumb__none")).toBeVisible();
    await expect(thumb.locator(".em-thumb__none")).toHaveText("No image");
    await expect(thumb.locator("img")).toBeHidden();
  });
});

test("an image failing while WIDER is on leaves the record usable", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const iiif = await routeIiif(page);
  iiif.info = [["*", "hold"]];
  await page.goto(SERVED[0].url);
  await expect.poll(() => iiif.held.length).toBeGreaterThan(0);

  await page.getByRole("button", { name: "Wider view" }).click();
  const head = page.locator(".record__head");
  await expect(head).toHaveAttribute("inert", "true");

  for (const route of iiif.held.splice(0)) {
    await route.fulfill({ status: 404, headers: CORS, body: "Not Found" });
  }
  await expect(stage(page).message).toHaveText(MESSAGE);
  await expect(head).not.toHaveAttribute("inert");
  await expect(page.locator(".record__body")).not.toHaveAttribute("inert");
});

test.describe("Wider view", () => {
  for (const [width, offered] of [
    [1280, true],
    [390, false],
  ] as const) {
    test(`the record viewer ${offered ? "offers" : "does not offer"} it at ${width}px`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      const iiif = await routeIiif(page);
      iiif.info = [["*", "ok"]];
      await page.goto(SERVED[0].url);
      await expect(stage(page).controls).toBeVisible();

      const wider = page.getByRole("button", { name: "Wider view" });
      if (offered) await expect(wider).toBeVisible();
      else await expect(wider).toBeHidden();
    });
  }

  test("the pages reader does not offer it", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    const iiif = await routeIiif(page);
    iiif.info = [["*", "ok"]];
    await page.goto(SERVED[1].url);
    await expect(stage(page).controls).toBeVisible();

    await expect(page.getByRole("button", { name: "Wider view" })).toHaveCount(
      0,
    );
  });
});

for (const width of [320, 1280]) {
  test(`at ${width}px the bar is never clipped, before and after a failure`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: width === 320 ? 640 : 900 });
    const iiif = await routeIiif(page);
    iiif.info = [["*", "ok"]];
    const s = stage(page);
    await page.goto(SERVED[0].url);
    await expect(s.controls).toBeVisible();
    await expectNothingClipped(page, false);

    iiif.info = [["*", "404"]];
    await s.viewer.evaluate((el) =>
      (el as HTMLElement & { retry(): void }).retry(),
    );
    await expect(s.message).toHaveText(MESSAGE);
    await expectNothingClipped(page, true);
  });
}
