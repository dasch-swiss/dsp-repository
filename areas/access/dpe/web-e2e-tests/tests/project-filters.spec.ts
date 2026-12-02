import { expect, test } from "@playwright/test";

const BASE_URL = "http://localhost:4000";

test.describe("facet form", () => {
  test("toggling a box updates the list in place and writes the canonical URL", async ({
    page,
  }) => {
    await page.goto(`${BASE_URL}/dpe/projects`);
    const count = page.locator("#project-results-count");
    await count.evaluate((el) => {
      (el as HTMLElement & { __marker?: boolean }).__marker = true;
    });
    const before = await count.textContent();
    await page.evaluate(() => {
      (window as Window & { __sameDocument?: boolean }).__sameDocument = true;
    });

    const box = page.locator("#filter-ongoing");
    await box.focus();
    await page.keyboard.press("Space");

    await expect(page).toHaveURL(`${BASE_URL}/dpe/projects?ongoing=true`);
    await expect(count).not.toHaveText(before ?? "");
    expect(
      await page.evaluate(
        () => (window as Window & { __sameDocument?: boolean }).__sameDocument,
      ),
    ).toBe(true);
    await expect(box).toBeFocused();
    expect(
      await count.evaluate(
        (el) => (el as HTMLElement & { __marker?: boolean }).__marker,
      ),
    ).toBe(true);
    await expect(page.locator("#project-filters-clear")).toContainText(
      "Clear all",
    );

    await page.reload();
    await expect(page.locator("#filter-ongoing")).toBeChecked();
  });

  test("after filtering, opening a project and Back, the boxes match the URL", async ({
    page,
  }) => {
    await page.goto(`${BASE_URL}/dpe/projects`);
    await page.locator("#filter-ongoing").check();
    await expect(page).toHaveURL(/ongoing=true/);
    await page
      .locator("#project-results a[href^='/dpe/projects/']")
      .first()
      .click();
    await expect(page).toHaveURL(/\/dpe\/projects\/[^?]+$/);
    await page.goBack();
    await expect(page).toHaveURL(/ongoing=true/);
    await expect(page.locator("#filter-ongoing")).toBeChecked();
  });

  test.describe("mobile panel", () => {
    test.use({ viewport: { width: 375, height: 812 } });

    test("opens without a request and closes with Escape, Close and the backdrop", async ({
      page,
    }) => {
      await page.goto(`${BASE_URL}/dpe/projects`);
      const trigger = page.getByRole("button", {
        name: "Filters",
        exact: true,
      });
      const panel = page.locator("#project-filters-panel");
      const requests: string[] = [];
      page.on("request", (r) => {
        if (r.url().startsWith(BASE_URL)) requests.push(r.url());
      });

      // Escape with the panel closed changes nothing.
      await page.keyboard.press("Escape");
      await expect(panel).toBeHidden();

      await trigger.click();
      await expect(panel).toBeVisible();
      await expect(trigger).toHaveAttribute("aria-expanded", "true");
      await expect(panel).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(panel).toBeHidden();
      await expect(trigger).toHaveAttribute("aria-expanded", "false");
      await expect(trigger).toBeFocused();

      await trigger.click();
      await page.getByRole("button", { name: "Close filters" }).click();
      await expect(panel).toBeHidden();
      await expect(trigger).toBeFocused();

      await trigger.click();
      // Below `md` the panel covers the whole width, so the backdrop has no free pixel.
      await page.locator("#project-filters-backdrop").dispatchEvent("click");
      await expect(panel).toBeHidden();
      await expect(trigger).toBeFocused();

      expect(requests).toEqual([]);
      await expect(page).toHaveURL(`${BASE_URL}/dpe/projects`);
    });
  });

  test.describe("reflow", () => {
    test.use({ viewport: { width: 320, height: 640 } });

    test("the open panel has no horizontal scroll and 24 px label rows", async ({
      page,
    }) => {
      await page.goto(`${BASE_URL}/dpe/projects`);
      await page.getByRole("button", { name: "Filters", exact: true }).click();
      await expect(page.locator("#project-filters-panel")).toBeVisible();
      const noHorizontalScroll = await page.evaluate(
        () =>
          document.documentElement.scrollWidth <=
          document.documentElement.clientWidth,
      );
      expect(noHorizontalScroll).toBe(true);
      const heights = await page
        .locator("#project-filters label")
        .evaluateAll((labels) =>
          labels.map((l) => l.getBoundingClientRect().height),
        );
      expect(heights.length).toBeGreaterThan(0);
      for (const h of heights) expect(h).toBeGreaterThanOrEqual(24);
    });
  });
});
