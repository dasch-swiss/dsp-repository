import { expect, test } from "./support/test";

test.describe("the header menu on a phone", () => {
  test.use({ viewport: { width: 375, height: 800 } });

  test("closes when Tab leaves it, so focus never sits under the open panel", async ({
    page,
  }) => {
    await page.goto("/cpe/incunabula/woodcuts");
    const menu = page.locator("#header-menu");
    await page.locator(".header__menu-btn").click();
    await expect(menu).toBeVisible();

    const focusInMenu = () =>
      page.evaluate(
        () =>
          document
            .querySelector("#header-menu")
            ?.contains(document.activeElement) ?? false,
      );
    await menu.locator("a[href]").first().focus();
    for (let presses = 0; presses < 20 && (await focusInMenu()); presses++) {
      await page.keyboard.press("Tab");
    }

    expect(await focusInMenu()).toBe(false);
    await expect(menu).toBeHidden();
  });

  test("closes when focus leaves it past the burger, so the skip link's Tab lands in the page", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("/cpe/incunabula/woodcuts");
    const menu = page.locator("#header-menu");
    await page.locator(".header__menu-btn").click();
    await menu.locator("a[href]").first().focus();
    await page.keyboard.press("Shift+Tab");
    await expect(page.locator(".header__menu-btn")).toBeFocused();
    await expect(menu).toBeVisible();

    const skip = page.locator(".skip-link");
    for (
      let presses = 0;
      presses < 10 &&
      !(await skip.evaluate((el) => el === document.activeElement));
      presses++
    ) {
      await page.keyboard.press("Shift+Tab");
    }
    await expect(skip).toBeFocused();
    await expect(menu).toBeHidden();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Tab");
    await expect(menu).toBeHidden();
    expect(
      await menu.evaluate((el) => el.contains(document.activeElement)),
    ).toBe(false);
  });

  test("stays open while Tab moves within it", async ({ page }) => {
    await page.goto("/cpe/incunabula/woodcuts");
    const menu = page.locator("#header-menu");
    await page.locator(".header__menu-btn").click();
    await menu.locator("a[href]").first().focus();
    await page.keyboard.press("Tab");

    await expect(menu).toBeVisible();
  });
});
