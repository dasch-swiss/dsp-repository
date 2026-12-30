import { expect, test } from "@playwright/test";

const PROJECTS = "http://localhost:4000/dpe/projects";

test.describe("the search box", () => {
  test("holds the term the list was searched with and suggests once it is edited", async ({
    page,
  }) => {
    await page.goto(`${PROJECTS}?search=incunabula`);
    const box = page.getByRole("combobox", { name: "Search projects" });
    await expect(box).toHaveValue("incunabula");

    const suggestions = page.locator("#search-results");
    await box.focus();
    await expect(suggestions).toBeHidden();
    await page.keyboard.press("Delete");
    await expect(suggestions).toContainText('Search for "ncunabula"');
  });
});
