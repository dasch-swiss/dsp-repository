import { expect, type Page, test } from "@playwright/test";

import { NOT_NOW_SHORTCODE, RDU_STATE } from "../playwright.config";
import { claimReview, decision, formPost, submitAs } from "./support/review";

// A retry would rerun the group against the state the failed attempt left.
test.describe.configure({ mode: "serial", retries: 0 });

test.use({ storageState: RDU_STATE });

const review = `/editor/review/${NOT_NOW_SHORTCODE}`;
const note = (page: Page) => page.locator('textarea[name="note"]');

/** Open `verb`'s prompt, leave the note empty, press "Not now" and await its own post. */
async function backOut(page: Page, verb: string) {
  const main = page.locator("main");
  await main.getByRole("button", { name: verb, exact: true }).click();
  await expect(note(page)).toBeVisible();
  await expect(note(page)).toHaveValue("");

  const answered = page.waitForResponse(
    (r) =>
      r.request().method() === "POST" && new URL(r.url()).pathname === review,
  );
  await main.getByRole("button", { name: "Not now" }).click();
  await answered;

  await expect(note(page)).toHaveCount(0);
  await expect(
    main.getByRole("button", { name: verb, exact: true }),
  ).toBeVisible();
}

test("the depositor submits a published project with Name changed", async ({
  browser,
}) => {
  await submitAs(browser, NOT_NOW_SHORTCODE, (form) =>
    form
      .locator('input[name="name"]')
      .fill(`Not now name ${NOT_NOW_SHORTCODE}`),
  );
});

test("Not now closes Reject's prompt while the note is empty", async ({
  page,
}) => {
  await claimReview(page, NOT_NOW_SHORTCODE);
  await backOut(page, "Reject");
});

test("Not now closes Request changes' prompt while the note is empty", async ({
  page,
}) => {
  await page.goto(review);
  await backOut(page, "Request changes");
});

test("with Reject's prompt open and its note empty, a decision change saves and the prompt stays open", async ({
  page,
}) => {
  await page.goto(review);
  const main = page.locator("main");
  await main.getByRole("button", { name: "Reject", exact: true }).click();
  await expect(note(page)).toBeVisible();

  const saved = formPost(page, review);
  await decision(page, "Name", "Accept").check();
  await saved;
  await expect(note(page)).toBeVisible();
  await expect(main.getByRole("button", { name: "Yes, reject" })).toBeVisible();

  await page.goto(review);
  await expect(decision(page, "Name", "Accept")).toBeChecked();
});
