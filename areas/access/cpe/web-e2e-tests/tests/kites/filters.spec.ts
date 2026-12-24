import {
  box,
  checkedValues,
  chips,
  copyLink,
  expectCopyLinkShowsTheSameView,
  expectCount,
  holdAnswersUntilReleased,
  KITES,
  order,
  queryOf,
  SPECIAL,
  search,
  view,
} from "../support/kites";
import { expect, test } from "../support/test";

test("a search, then a tick: both apply", async ({ page }) => {
  await page.goto(KITES);

  await search(page).pressSequentially("silk");
  await expectCount(page, "15 of 30 kites");
  await box(page, "Delta").click();

  await expectCount(page, "5 of 30 kites");
  await expect(chips(page)).toHaveText(['"silk"×', "Delta×"]);
  await expectCopyLinkShowsTheSameView(page);
});

test("a tick, then a search: both apply", async ({ page }) => {
  await page.goto(KITES);

  await box(page, "Delta").click();
  await expectCount(page, "10 of 30 kites");
  await search(page).pressSequentially("silk");

  await expectCount(page, "5 of 30 kites");
  await expect(chips(page)).toHaveText(['"silk"×', "Delta×"]);
});

test("a filter starts the list at its first page", async ({ page }) => {
  await page.goto(`${KITES}?page=3`);

  await box(page, "Plain").click();

  await expectCount(page, "24 of 30 kites");
  await expect(
    page.getByRole("navigation", { name: "Page navigation, Page 1 of 2" }),
  ).toBeVisible();
});

test("two quick ticks both apply", async ({ page }) => {
  await page.goto(KITES);
  const answers = await holdAnswersUntilReleased(page);

  await box(page, "Delta").click();
  await box(page, "Plain").click();
  await expect.poll(() => answers.asked.length).toBe(2);
  await answers.release();

  await expectCount(page, "8 of 30 kites");
  expect(await checkedValues(page)).toEqual(["shape-delta", "mark-plain"]);
});

test("what is typed while an answer arrives stays", async ({ page }) => {
  await page.clock.install({ time: new Date("2026-01-01T12:00:00") });
  await page.goto(KITES);
  await page.clock.pauseAt(new Date("2026-01-01T13:00:00"));
  const answers = await holdAnswersUntilReleased(page);

  await search(page).pressSequentially("si");
  await page.clock.runFor(300);
  await expect.poll(() => answers.asked.length).toBe(1);
  await search(page).pressSequentially("lk");
  await search(page).press("ArrowLeft");
  await answers.release();

  await expect(chips(page)).toHaveText(['"si"×']);
  await expect(search(page)).toHaveValue("silk");
  await expect(search(page)).toBeFocused();
  expect(
    await search(page).evaluate((el: HTMLInputElement) => el.selectionStart),
  ).toBe(3);

  await page.clock.runFor(300);
  await expect(chips(page)).toHaveText(['"silk"×']);
});

test("Space ticks and unticks a box and focus stays on it", async ({
  page,
}) => {
  await page.goto(KITES);
  const special = box(page, SPECIAL);

  await special.focus();
  await page.keyboard.press("Space");
  await expectCount(page, "6 of 30 kites");
  await expect(special).toBeFocused();
  expect(await checkedValues(page)).toEqual([`mark-${SPECIAL}`]);

  await page.keyboard.press("Space");
  await expectCount(page, "30 kites");
  await expect(special).toBeFocused();
  expect(await checkedValues(page)).toEqual([]);
});

test('inside "Show N more", Space keeps the focus, the fold and the other boxes', async ({
  page,
}) => {
  await page.goto(KITES);
  const fold = page.locator(".facet-group__more");
  await page.getByText("Show 6 more options").click();
  const third = fold.getByRole("checkbox").nth(2);
  const value = await third.getAttribute("value");

  await third.focus();
  await page.keyboard.press("Space");
  await expectCount(page, "1 of 30 kites");
  await expect(fold.locator(":focus")).toHaveValue(value ?? "");
  expect(await checkedValues(page)).toEqual([value]);

  await page.keyboard.press("Space");
  await expectCount(page, "30 kites");
  await expect(fold.locator(":focus")).toHaveValue(value ?? "");
  expect(await checkedValues(page)).toEqual([]);
  await expect(fold).toHaveAttribute("open");
});

test("the folded panel of a narrow window stays open across answers", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(KITES);
  const panel = page.locator(".facet-panel__disclosure");
  await panel.locator(".facet-panel__toggle").click();

  await box(page, "Delta").click();
  await expectCount(page, "10 of 30 kites");
  await box(page, "Delta").click();
  await expectCount(page, "30 kites");

  await expect(panel).toHaveAttribute("open");
  await expect(box(page, "Delta")).toBeVisible();
});

for (const [name, submit] of [
  ["Enter", (page) => search(page).press("Enter")],
  ["the arrow", (page) => page.locator(".search-bar__go").click()],
] satisfies [
  string,
  (page: import("@playwright/test").Page) => Promise<void>,
][]) {
  test(`${name} navigates to the view while an answer is on its way`, async ({
    page,
  }) => {
    await page.goto(KITES);
    const answers = await holdAnswersUntilReleased(page);
    await box(page, "Delta").click();
    await expect.poll(() => answers.asked.length).toBe(1);

    await search(page).fill("silk");
    await submit(page);

    await page.waitForURL(/\bq=silk\b/);
    expect(queryOf(page.url()).getAll("shape")).toEqual(["shape-delta"]);
    await expectCount(page, "5 of 30 kites");
    await expect(search(page)).toHaveValue("silk");
  });
}

test("× empties the search, keeps the facet and focuses the field", async ({
  page,
}) => {
  await page.goto(KITES);
  await box(page, "Delta").click();
  await search(page).pressSequentially("silk");
  await expectCount(page, "5 of 30 kites");

  await page.getByRole("button", { name: "Clear search" }).click();

  await expectCount(page, "10 of 30 kites");
  await expect(search(page)).toHaveValue("");
  await expect(search(page)).toBeFocused();
  await expect(chips(page)).toHaveText(["Delta×"]);
  await expect(copyLink(page)).not.toHaveAttribute("href", /[?&]q=/);
});

test("× during a search's answer leaves no trace of the search", async ({
  page,
}) => {
  await page.goto(KITES);
  const answers = await holdAnswersUntilReleased(page);
  await search(page).pressSequentially("silk");
  await expect.poll(() => answers.asked.at(-1)?.get("q")).toBe("silk");

  await page.getByRole("button", { name: "Clear search" }).click();
  await expect.poll(() => answers.asked.at(-1)?.get("q")).toBe("");
  await box(page, "Delta").click();
  await answers.release();

  await expectCount(page, "10 of 30 kites");
  await expect(search(page)).toHaveValue("");
  await expect(chips(page)).toHaveText(["Delta×"]);
});

test("chips and clears navigate to the view without their filter", async ({
  page,
}) => {
  const all = `${KITES}?shape=shape-box&shape=shape-delta&mark=mark-plain&q=silk`;
  const link = (name: string) => page.getByRole("link", { name, exact: true });

  await page.goto(all);
  await link('Clear search: "silk"').click();
  await expect(page).toHaveURL(
    `${KITES}?shape=shape-box&shape=shape-delta&mark=mark-plain`,
  );
  await expectCount(page, "16 of 30 kites");

  await link("Remove filter: Box").click();
  await expect(page).toHaveURL(`${KITES}?shape=shape-delta&mark=mark-plain`);
  await expectCount(page, "8 of 30 kites");

  await page
    .getByRole("group", { name: "Mark" })
    .getByRole("link", { name: "clear" })
    .click();
  await expect(page).toHaveURL(`${KITES}?shape=shape-delta`);
  await expectCount(page, "10 of 30 kites");

  await page.goto(all);
  await link("Clear all").click();
  await expect(page).toHaveURL(KITES);
  await expectCount(page, "30 kites");
  expect(await checkedValues(page)).toEqual([]);
});

test("Back from a record shows boxes that agree with the list", async ({
  page,
}) => {
  await page.goto(KITES);
  await box(page, "Delta").click();
  await expectCount(page, "10 of 30 kites");
  await page.getByRole("link", { name: /^Kite 07/ }).click();
  await expect(page).toHaveURL(`${KITES}/kite-01`);

  await page.goBack();

  await expectCount(page, "30 kites");
  expect(await checkedValues(page)).toEqual([]);
});

test("the focus stays on its box when an answer lacks an option above it", async ({
  page,
}) => {
  await page.goto(KITES);
  await page.route("**/_browse?**", async (route) => {
    const response = await route.fetch();
    const body = await response.text();
    const without = body.replace(
      /<li class="facet-option">(?:(?!<\/li>).)*value="shape-box".*?<\/li>/,
      "",
    );
    expect(without).not.toBe(body);
    await route.fulfill({ response, body: without });
  });

  await box(page, "Delta").focus();
  await page.keyboard.press("Space");

  await expectCount(page, "10 of 30 kites");
  await expect(box(page, "Box")).toHaveCount(0);
  await expect(box(page, "Delta")).toBeFocused();
  expect(await checkedValues(page)).toEqual(["shape-delta"]);
});

test("an order, then a tick at once: the search and both survive", async ({
  page,
}) => {
  await page.goto(`${KITES}?mark=mark-plain&q=silk`);
  const answers = await holdAnswersUntilReleased(page);

  await order(page).click();
  await page.getByRole("button", { name: "By span" }).click();
  await expect(page.locator("#orderctl")).not.toHaveAttribute("open");
  await expect(order(page)).toBeFocused();
  await box(page, "Delta").click();
  await expect.poll(() => answers.asked.length).toBe(2);
  await answers.release();

  await expectCount(page, "4 of 30 kites");
  await expect(order(page)).toHaveAccessibleName("Order: By span");
  expect((await view(page)).rows).toEqual(
    ["01", "04", "07", "13"].reverse().map((id) => `${KITES}/kite-${id}`),
  );
  await expectCopyLinkShowsTheSameView(page);
});

test("an order panel opened during an answer stays open", async ({ page }) => {
  await page.goto(KITES);
  const answers = await holdAnswersUntilReleased(page);
  await box(page, "Delta").click();
  await order(page).click();

  await answers.release();

  await expectCount(page, "10 of 30 kites");
  await expect(page.locator("#orderctl")).toHaveAttribute("open");
  await expect(page.getByRole("button", { name: "By span" })).toBeVisible();
});

test("the grid view keeps the filters, and a tick keeps the grid", async ({
  page,
}) => {
  await page.goto(KITES);
  await box(page, "Delta").click();
  await expectCount(page, "10 of 30 kites");

  await page.getByRole("link", { name: "Grid", exact: true }).click();
  await page.waitForURL(/\bview=grid\b/);
  expect(queryOf(page.url()).getAll("shape")).toEqual(["shape-delta"]);
  await box(page, "Plain").click();

  await expectCount(page, "8 of 30 kites");
  await expect(page.locator(".gm__tile")).toHaveCount(8);
  await expect(
    page.getByRole("link", { name: "Grid", exact: true }),
  ).toHaveAttribute("aria-current", "true");
});

test("another language keeps the filters", async ({ page }) => {
  await page.goto(KITES);
  await box(page, "Delta").click();
  await expectCount(page, "10 of 30 kites");

  await page.locator(".lang-menu > summary").click();
  await page.getByRole("link", { name: /^Deutsch/ }).click();

  await expect(page.locator("html")).toHaveAttribute("lang", "de");
  await expectCount(page, "10 von 30 Drachen");
  expect(await checkedValues(page)).toEqual(["shape-delta"]);

  await box(page, "Ohne").click();
  await expectCount(page, "8 von 30 Drachen");
});

test("another appearance keeps the filters", async ({ page }) => {
  await page.goto(KITES);
  await box(page, "Delta").click();
  await expectCount(page, "10 of 30 kites");

  await page.locator(".theme-toggle").click();

  await expect(page.locator("html")).toHaveAttribute("data-appearance", "dark");
  await expectCount(page, "10 of 30 kites");
  expect(await checkedValues(page)).toEqual(["shape-delta"]);
});

test("Copy link copies the view, and the address bar never changes", async ({
  page,
  context,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.goto(KITES);

  await search(page).pressSequentially("silk");
  await expectCount(page, "15 of 30 kites");
  await box(page, "Delta").click();
  await expectCount(page, "5 of 30 kites");
  await order(page).click();
  await page.getByRole("button", { name: "By span" }).click();
  await expect(order(page)).toHaveAccessibleName("Order: By span");
  await expect(page).toHaveURL(KITES);

  await copyLink(page).click();
  await expect(
    page.getByText("Link to this view copied to the clipboard"),
  ).toBeAttached();
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  expect(Object.fromEntries(queryOf(copied))).toEqual({
    q: "silk",
    shape: "shape-delta",
    sort: "span",
  });
  await expect(page).toHaveURL(KITES);

  const shown = await view(page);
  await page.goto(copied);
  expect(await view(page)).toEqual(shown);
});

test("a value of special characters is ticked, linked and removed", async ({
  page,
}) => {
  await page.goto(KITES);
  await box(page, "Delta").click();
  await box(page, SPECIAL).click();
  await expectCount(page, "2 of 30 kites");
  await expectCopyLinkShowsTheSameView(page);
  expect(queryOf(page.url()).getAll("mark")).toEqual([`mark-${SPECIAL}`]);

  await page.getByRole("link", { name: `Remove filter: ${SPECIAL}` }).click();

  await expect(page).toHaveURL(`${KITES}?shape=shape-delta`);
  await expectCount(page, "10 of 30 kites");
});

test("a search of special characters comes back as typed", async ({ page }) => {
  await page.goto(KITES);

  await search(page).fill(`silk ${SPECIAL}`);
  await search(page).press("Enter");

  await page.waitForURL(/\bq=silk/);
  await expect(search(page)).toHaveValue(`silk ${SPECIAL}`);
  await expect(chips(page)).toHaveText([`"silk ${SPECIAL}"×`]);
});

test("query keys named like form properties do not break the form", async ({
  page,
}) => {
  await page.goto(`${KITES}?elements=1&checkValidity=1`);

  await box(page, "Delta").click();
  await expectCount(page, "10 of 30 kites");
  await order(page).click();
  await page.getByRole("button", { name: "By span" }).click();
  await expect(order(page)).toHaveAccessibleName("Order: By span");
  await search(page).fill("silk");
  await search(page).press("Enter");

  await page.waitForURL(/\bq=silk\b/);
  await expectCount(page, "5 of 30 kites");
});

test("ticking a box moves no box", async ({ page }) => {
  await page.goto(KITES);
  const places = () =>
    page.getByRole("checkbox").evaluateAll((boxes) =>
      boxes.map((el) => {
        const { x, y } = el.getBoundingClientRect();
        return { id: el.id, x, y: y + window.scrollY };
      }),
    );
  await page.getByText("Show 6 more options").click();
  const before = await places();
  expect(before).toHaveLength(23);

  await box(page, "Sled").click();
  await expectCount(page, "10 of 30 kites");

  expect(await places()).toEqual(before);
});

test("a list on a parameterised route is narrowed under its own address", async ({
  page,
}) => {
  const exhibition = "/cpe/kites/exhibitions/spring";
  await page.goto(exhibition);
  await expectCount(page, "15 kites");

  await box(page, "Delta").click();

  await expectCount(page, "5 of 15 kites");
  await expect(copyLink(page)).toHaveAttribute(
    "href",
    new RegExp(`${exhibition}\\?shape=shape-delta$`),
  );
  await expectCopyLinkShowsTheSameView(page);
});

test("forced colours mark the current order and view", async ({ page }) => {
  await page.emulateMedia({ forcedColors: "active" });
  await page.goto(KITES);
  await order(page).click();
  const colours = (selector: string) =>
    page.locator(selector).evaluateAll((els) =>
      els.map((el) => {
        const { backgroundColor, color } = getComputedStyle(el);
        return { backgroundColor, color };
      }),
    );
  const highlight = await page.evaluate(() => {
    const probe = document.body.appendChild(document.createElement("div"));
    probe.style.cssText =
      "forced-color-adjust:none;background:Highlight;color:HighlightText";
    const { backgroundColor, color } = getComputedStyle(probe);
    probe.remove();
    return { backgroundColor, color };
  });

  for (const control of [".orderctl__opt", ".viewtoggle__opt"]) {
    const [current] = await colours(`${control}[aria-current="true"]`);
    const others = await colours(`${control}:not([aria-current="true"])`);
    expect(current).toEqual(highlight);
    expect(others.length).toBeGreaterThan(0);
    for (const other of others) {
      expect(other.backgroundColor).not.toBe(highlight.backgroundColor);
    }
  }
});

for (const [name, appearance, forcedColors] of [
  ["light", "light", "none"],
  ["dark", "dark", "none"],
  ["forced colours", "light", "active"],
] as const) {
  test(`${name}: the focus ring of the order and view options is inside them and stands out`, async ({
    page,
  }) => {
    await page.emulateMedia({ forcedColors });
    await page.goto(`${KITES}?view=grid&appearance=${appearance}`);
    await expect(page.locator('html[data-appearance="dark"]')).toHaveCount(
      appearance === "dark" ? 1 : 0,
    );
    await order(page).press("Enter");

    for (const control of [".orderctl__opt", ".viewtoggle__opt"]) {
      for (const state of ['[aria-current="true"]', ":not([aria-current])"]) {
        const option = page.locator(`${control}${state}`).first();
        await option.focus();
        const ring = await option.evaluate((el) => {
          const pixel = document.createElement("canvas").getContext("2d", {
            willReadFrequently: true,
          });
          if (!pixel) throw new Error("no canvas");
          const luminance = (...layers: string[]) => {
            for (const layer of layers) {
              pixel.fillStyle = layer;
              pixel.fillRect(0, 0, 1, 1);
            }
            const [r, g, b] = [...pixel.getImageData(0, 0, 1, 1).data].map(
              (c) =>
                c / 255 <= 0.04045
                  ? c / 255 / 12.92
                  : ((c / 255 + 0.055) / 1.055) ** 2.4,
            );
            return 0.2126 * r + 0.7152 * g + 0.0722 * b;
          };
          const fills: string[] = [];
          for (let at: Element | null = el; at; at = at.parentElement) {
            fills.unshift(getComputedStyle(at).backgroundColor);
          }
          const { outlineColor, outlineOffset, outlineStyle, outlineWidth } =
            getComputedStyle(el);
          const [dark, light] = [
            luminance("white", ...fills),
            luminance("white", ...fills, outlineColor),
          ].sort((a, b) => a - b);
          return {
            contrast: (light + 0.05) / (dark + 0.05),
            style: outlineStyle,
            reach:
              Number.parseFloat(outlineOffset) +
              Number.parseFloat(outlineWidth),
          };
        });
        expect(ring.style, `${control}${state}`).toBe("solid");
        expect(ring.reach, `${control}${state}`).toBeLessThanOrEqual(0);
        expect(ring.contrast, `${control}${state}`).toBeGreaterThanOrEqual(3);
      }
    }
  });
}
