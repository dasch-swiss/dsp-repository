import { expect, test } from "@playwright/test";

const BASE_URL = "http://localhost:4000/dpe";

// A cover image is optional by design: it is onboarded per project on request.
// Whether a project page renders its <img> or the placeholder is decided on the
// server and tested over plain HTTP in `dpe-server`.

const COVER_URL_PREFIX = "/assets/images/";
// The hero cover sits in `figure > div.overflow-hidden`. Scoping to it keeps the
// sidebar's cc-licence badges (also served from /assets/images/) out of the way.
const HERO = "figure > div.overflow-hidden";

test.describe("Cover image: server-side fallback (DEV-7128)", () => {
  test("the projects listing requests no cover image that 404s", async ({
    page,
  }) => {
    const notFound: string[] = [];
    page.on("response", (response) => {
      const url = response.url();
      if (url.includes(COVER_URL_PREFIX) && response.status() === 404) {
        notFound.push(`${response.status()} ${url}`);
      }
    });

    await page.goto(`${BASE_URL}/projects`);
    await page.waitForLoadState("networkidle");

    // Every cover the page asks for is one the server confirmed exists, so a 404
    // here means the render decision and the asset directory have drifted apart.
    expect(notFound).toEqual([]);

    // Guard against the assertion passing because nothing was requested at all.
    const covers = page.locator(`${HERO} img`);
    expect(await covers.count()).toBeGreaterThan(0);
  });
});
