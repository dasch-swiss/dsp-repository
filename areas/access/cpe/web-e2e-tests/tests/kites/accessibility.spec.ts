import { expectNoViolations } from "../support/axe-helpers";
import { box, expectCount, KITES, order, search } from "../support/kites";
import { expect, test } from "../support/test";

for (const [name, path] of [
  ["the unfiltered list", KITES],
  [
    "a filtered list",
    `${KITES}?shape=shape-delta&workshop=workshop-w13&q=silk`,
  ],
  ["a search without a match", `${KITES}?q=nothing`],
  ["a filtered grid", `${KITES}?shape=shape-delta&view=grid`],
]) {
  test(`${name} has no violations`, async ({ page }) => {
    const response = await page.goto(path);
    expect(response?.status()).toBe(200);

    await expectNoViolations(page);
  });
}

test("a list filtered in place has no violations, its folds and order panel open", async ({
  page,
}) => {
  await page.goto(KITES);
  await page.getByText("Show 6 more options").click();
  await box(page, "Delta").click();
  await search(page).pressSequentially("silk");
  await expectCount(page, "5 of 30 kites");
  await order(page).click();

  await expectNoViolations(page);
});
