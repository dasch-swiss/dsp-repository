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

  test("Enter keeps a filter checked since the page was loaded", async ({
    page,
  }) => {
    await page.goto(PROJECTS);
    await page.locator("#filter-finished").check();
    await expect(page).toHaveURL(`${PROJECTS}?finished=true`);

    const box = page.getByRole("combobox", { name: "Search projects" });
    await box.fill("incunabula");
    await Promise.all([page.waitForEvent("load"), box.press("Enter")]);

    const params = new URL(page.url()).searchParams;
    expect(params.get("search")).toBe("incunabula");
    expect(params.get("finished")).toBe("true");
    await expect(page.locator("#filter-finished")).toBeChecked();
    await expect(box).toHaveValue("incunabula");
  });

  test("the dropdown's search link keeps the checked filters", async ({
    page,
  }) => {
    await page.goto(PROJECTS);
    await page.locator("#filter-finished").check();
    await expect(page).toHaveURL(`${PROJECTS}?finished=true`);

    await page
      .getByRole("combobox", { name: "Search projects" })
      .pressSequentially("incunabula");
    const link = page.getByRole("link", { name: /^Search for/ });
    await expect(link).toHaveAttribute(
      "href",
      "/dpe/projects?finished=true&search=incunabula",
    );
    await link.click();
    await expect(page.locator("#filter-finished")).toBeChecked();
    await expect(page).toHaveURL(`${PROJECTS}?finished=true&search=incunabula`);
  });

  test("a filter change keeps the searched term", async ({ page }) => {
    await page.goto(`${PROJECTS}?search=incunabula`);
    await page.locator("#filter-finished").check();
    await expect(page).toHaveURL(`${PROJECTS}?finished=true&search=incunabula`);
  });
});
