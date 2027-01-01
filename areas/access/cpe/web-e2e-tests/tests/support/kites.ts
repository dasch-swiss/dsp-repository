import type { Page, Route } from "@playwright/test";
import { expect } from "./test";

export const KITES = "/cpe/kites/kites";
export const SPECIAL = "a&b=c+d é";

export const box = (page: Page, label: string) =>
  page.getByRole("checkbox", { name: label });

export const search = (page: Page) =>
  page.getByRole("searchbox", { name: "Search" });

export const order = (page: Page) => page.locator("#orderctl > summary");

export const chips = (page: Page) => page.locator(".filterchip");

export const copyLink = (page: Page) =>
  page.getByRole("link", { name: /^Copy link to this view/ });

export async function expectCount(page: Page, count: string) {
  await expect(page.locator("#browse-count")).toHaveText(count);
}

export async function checkedValues(page: Page) {
  return page
    .getByRole("checkbox", { checked: true, includeHidden: true })
    .evaluateAll((boxes) => boxes.map((el) => (el as HTMLInputElement).value));
}

export async function view(page: Page) {
  return {
    count: await page.locator("#browse-count").textContent(),
    rows: await page
      .locator(".resource-list-section")
      .getByRole("link", { name: /^Kite \d\d/ })
      .evaluateAll((links) => links.map((el) => el.getAttribute("href"))),
    checked: await checkedValues(page),
    query: await search(page).inputValue(),
    order: await order(page).getAttribute("aria-label"),
    chips: await chips(page).allTextContents(),
  };
}

export async function expectCopyLinkShowsTheSameView(page: Page) {
  const shown = await view(page);
  const href = await copyLink(page).getAttribute("href");
  await page.goto(href ?? "");
  expect(await view(page)).toEqual(shown);
}

export function queryOf(url: string) {
  return new URL(url).searchParams;
}

export async function holdAnswersUntilReleased(page: Page) {
  const asked: URLSearchParams[] = [];
  const held: Route[] = [];
  let holding = true;
  await page.route("**/_browse?**", async (route) => {
    asked.push(queryOf(route.request().url()));
    if (holding) held.push(route);
    else await route.continue();
  });
  return {
    asked,
    async release() {
      holding = false;
      for (const route of held.splice(0)) {
        await route.continue().catch(() => undefined);
      }
    },
  };
}
