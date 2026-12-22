import type { Page } from "@playwright/test";
import { expect, test } from "./support/test";

const FIXTURE = "/cpe/incunabula/_fixture-viewer-zoom";
const CORS = { "Access-Control-Allow-Origin": "*" };

const PIXEL_PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=",
  "base64",
);

type Zoom = {
  zoomPercent: number;
  atHome: boolean;
  atMin: boolean;
  ratioToHome: number;
};
type Recorder = Window & { __zoom?: Zoom };
type Viewer = HTMLElement & {
  zoomIn(): void;
  zoomOut(): void;
  goHome(): void;
};

const VIEWER_WIDTH = 1200;
const WHOLE_IMAGE_WIDTH = 150;

async function routeIiif(
  page: Page,
  width: number,
  height: number,
): Promise<void> {
  await page.route(
    (url) => url.hostname !== "127.0.0.1",
    (route) => {
      const url = route.request().url();
      if (!url.endsWith("/info.json"))
        return route.fulfill({
          headers: CORS,
          contentType: "image/png",
          body: PIXEL_PNG,
        });
      return route.fulfill({
        headers: CORS,
        contentType: "application/json",
        body: JSON.stringify({
          "@context": "http://iiif.io/api/image/2/context.json",
          "@id": url.slice(0, -"/info.json".length),
          protocol: "http://iiif.io/api/image",
          width,
          height,
          profile: ["http://iiif.io/api/image/2/level2.json"],
        }),
      });
    },
  );
}

async function openViewer(
  page: Page,
  image: { width: number; height: number },
  options?: string,
): Promise<void> {
  await routeIiif(page, image.width, image.height);
  const attr = options === undefined ? "" : ` options='${options}'`;
  await page.route(`**${FIXTURE}`, (route) =>
    route.fulfill({
      contentType: "text/html",
      body: `<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><title>Viewer</title>
<style>body{margin:0} image-viewer{--iv-margin:0px;width:${VIEWER_WIDTH}px;height:300px}</style>
<script>addEventListener("viewer-zoom", (e) => { window.__zoom = e.detail; });</script>
<script type="module" src="_static/image-viewer/image-viewer.js"></script></head>
<body><image-viewer tile-sources='["https://iiif.example/a/info.json"]'${attr}></image-viewer></body></html>`,
    }),
  );
  await page.setViewportSize({ width: 1280, height: 600 });
  await page.goto(FIXTURE);
  await expect
    .poll(async () => (await zoom(page))?.zoomPercent ?? null)
    .not.toBeNull();
}

const zoom = (page: Page) =>
  page.evaluate(() => (window as Recorder).__zoom as Zoom);

const call = (page: Page, method: "zoomIn" | "zoomOut" | "goHome") =>
  page
    .locator("image-viewer")
    .evaluate((el, name) => (el as Viewer)[name](), method);

const badge = (page: Page) => page.locator("image-viewer [part=overzoom]");

test("home_fit width spans the viewer's width, and zooming out reaches the whole image and stops at a tenth of it", async ({
  page,
}) => {
  await openViewer(
    page,
    { width: 2400, height: 4800 },
    '{"home_fit":"width","animation_time":0}',
  );
  expect(await zoom(page)).toMatchObject({
    zoomPercent: 50,
    atHome: true,
    atMin: false,
  });

  for (let i = 0; i < 20; i++) await call(page, "zoomOut");
  const out = await zoom(page);
  expect(out.atMin).toBe(true);
  expect(out.ratioToHome).toBeCloseTo(
    0.1 * (WHOLE_IMAGE_WIDTH / VIEWER_WIDTH),
    4,
  );

  await call(page, "goHome");
  expect(await zoom(page)).toMatchObject({ zoomPercent: 50, atHome: true });
});

test("the wheel zooms out to the same floor", async ({ page }) => {
  await openViewer(
    page,
    { width: 2400, height: 4800 },
    '{"home_fit":"width","animation_time":0}',
  );
  await page.mouse.move(600, 150);
  // OpenSeadragon drops a wheel event that follows another too closely, hence the interval.
  await expect
    .poll(
      async () => {
        await page.mouse.wheel(0, 400);
        return (await zoom(page)).atMin;
      },
      { intervals: [60] },
    )
    .toBe(true);
  expect((await zoom(page)).ratioToHome).toBeCloseTo(
    0.1 * (WHOLE_IMAGE_WIDTH / VIEWER_WIDTH),
    3,
  );
});

test("a configured floor of 1 stops at the whole image, not at the home position", async ({
  page,
}) => {
  await openViewer(
    page,
    { width: 2400, height: 4800 },
    '{"home_fit":"width","min_zoom_image_ratio":1,"animation_time":0}',
  );
  for (let i = 0; i < 20; i++) await call(page, "zoomOut");
  const out = await zoom(page);
  expect(out.atMin).toBe(true);
  expect(out.ratioToHome).toBeCloseTo(WHOLE_IMAGE_WIDTH / VIEWER_WIDTH, 4);
});

for (const [name, options] of [
  ["without options", undefined],
  ["with home_fit width", '{"home_fit":"width","animation_time":0}'],
] as const) {
  test(`a small image opens at its native size, ${name}`, async ({ page }) => {
    await openViewer(page, { width: 200, height: 100 }, options);
    expect(await zoom(page)).toMatchObject({
      zoomPercent: 100,
      atHome: true,
      atMin: false,
    });
    await expect(badge(page)).toBeHidden();

    await call(page, "zoomIn");
    await expect(badge(page)).toHaveText(
      "Over-zoom 1.5× · beyond native resolution",
    );
    await expect(badge(page)).toHaveCSS("color", "rgb(255, 255, 255)");
  });
}

test("a view left at home stays there when the viewer changes size, without options", async ({
  page,
}) => {
  await openViewer(page, { width: 4800, height: 1200 });
  expect(await zoom(page)).toMatchObject({ zoomPercent: 25, atHome: true });
  await page.locator("image-viewer").evaluate((el) => {
    el.style.height = "240px";
  });
  await expect.poll(async () => (await zoom(page)).zoomPercent).toBe(20);
  await page.locator("image-viewer").evaluate((el) => {
    el.style.height = "300px";
  });
  await expect.poll(async () => (await zoom(page)).zoomPercent).toBe(25);
  expect((await zoom(page)).atHome).toBe(true);
});

test("the reader's zoom buttons: zoom out works at fit and stops at the floor, fit returns", async ({
  page,
}) => {
  await routeIiif(page, 2400, 3600);
  await page.goto("/cpe/incunabula/strips/l-10");
  const out = page.getByRole("button", { name: "Zoom out" });
  const home = page.locator(".vgroup .vctl").nth(1);
  const scale = page.locator(".rv__scale");
  await expect(home).toHaveAttribute("aria-disabled", "true");
  await expect(scale).toHaveText("FIT");
  await expect(out).toHaveAttribute("aria-disabled", "false");

  await out.click();
  await expect(scale).toHaveText("×0.67");
  await expect(home).toHaveAttribute("aria-disabled", "false");
  for (let i = 0; i < 5; i++) await out.click();
  await expect(out).toHaveAttribute("aria-disabled", "true");
  await expect(scale).toHaveText("×0.10");

  await home.click();
  await expect(scale).toHaveText("FIT");
  await expect(out).toHaveAttribute("aria-disabled", "false");
});
