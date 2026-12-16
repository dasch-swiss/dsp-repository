import { expect, type Page, test } from "@playwright/test";

import { RDU_STATE, REVIEW_ROWS_SHORTCODE } from "../playwright.config";
import {
  claimReview,
  editDisclosure,
  openEdit,
  saveDecisions,
  submitAs,
} from "./support/review";

// A retry would rerun the group against the state the failed attempt left.
test.describe.configure({ mode: "serial", retries: 0 });

test.use({ storageState: RDU_STATE });

const review = `/editor/review/${REVIEW_ROWS_SHORTCODE}`;
const FIELD = "alternativeNames";
const edited = `Review rows alternative name ${REVIEW_ROWS_SHORTCODE}`;
const added = `Review rows added name ${REVIEW_ROWS_SHORTCODE}`;

/**
 * The in-place editor's rows for the field. Child combinators, for the reason
 * `row-controls.spec.ts` gives: an empty field still emits a sentinel input.
 */
const rows = (page: Page) =>
  page.locator(
    `#review-form fieldset#${FIELD} > ol.repeatable-rows > li.repeatable-row`,
  );

/**
 * Click a row control and await its post. Any post under the review URL, not only the control's
 * own: a control whose URL Datastar discards posts the review form's fixed URL instead, answers
 * 200 and changes nothing, so the row count after it is the load-bearing assertion.
 */
async function clickPosting(page: Page, control: () => Promise<void>) {
  const answered = page.waitForResponse(
    (r) =>
      r.request().method() === "POST" &&
      new URL(r.url()).pathname.startsWith(review),
  );
  await control();
  await answered;
}

let submitted = 0;

test("the depositor submits a published project with an alternative name changed", async ({
  browser,
}) => {
  await submitAs(browser, REVIEW_ROWS_SHORTCODE, async (form) => {
    const field = form.locator(`fieldset#${FIELD}`);
    submitted = await field
      .locator("> ol.repeatable-rows > li.repeatable-row")
      .count();
    await field
      .locator('li.repeatable-row input[name$=".text"]')
      .first()
      .fill(edited);
  });
  expect(
    submitted,
    "the premise: the project has more than one alternative name",
  ).toBeGreaterThan(1);
});

test("Add appends a row to the in-place editor, which stays open, and a filled row is stored", async ({
  page,
}) => {
  await claimReview(page, REVIEW_ROWS_SHORTCODE);
  await expect(rows(page)).toHaveCount(submitted);

  await openEdit(page, FIELD);
  await clickPosting(page, () =>
    page.locator(`#review-form [formaction$="/${FIELD}/add"]`).click(),
  );
  await expect(rows(page)).toHaveCount(submitted + 1);
  await expect(
    editDisclosure(page, FIELD),
    "the region replaced by Add's answer keeps the editor open",
  ).toHaveAttribute("open", "");

  const last = rows(page).last();
  await last.locator('input[name$=".text"]').fill(added);
  await last.locator("select").selectOption("en");
  // Await the save's own post: Add's answer already shows the notice `saveDecisions` waits for.
  await clickPosting(page, () => saveDecisions(page));

  await page.goto(review);
  await expect(rows(page)).toHaveCount(submitted + 1);
});

test("Remove drops a row from the in-place editor, and the removal is stored", async ({
  page,
}) => {
  await page.goto(review);
  await openEdit(page, FIELD);
  const removes = page.locator(
    `#review-form fieldset#${FIELD} [formaction$="/remove"]`,
  );
  await clickPosting(page, () => removes.last().click());
  await expect(rows(page)).toHaveCount(submitted);
  await expect(editDisclosure(page, FIELD)).toHaveAttribute("open", "");
  await expect(
    rows(page).last().locator('input[name$=".text"]').first(),
  ).toBeFocused();

  await page.goto(review);
  await expect(rows(page)).toHaveCount(submitted);
  await expect(rows(page).locator('input[name$=".text"]').first()).toHaveValue(
    edited,
  );
});

test("Enter in an in-place input saves and adds or removes no row", async ({
  page,
}) => {
  await page.goto(review);
  await expect(rows(page)).toHaveCount(submitted);
  await openEdit(page, FIELD);

  // The submission changes only this field, so it holds the page's in-place text inputs.
  const saved = page.waitForResponse(
    (r) =>
      r.request().method() === "POST" && new URL(r.url()).pathname === review,
  );
  await rows(page).first().locator('input[name$=".text"]').press("Enter");
  await saved;

  await expect(rows(page)).toHaveCount(submitted);
  await page.goto(review);
  await expect(rows(page)).toHaveCount(submitted);
});

test("Save with an invalid value in a closed Edit opens it and stores nothing", async ({
  page,
}) => {
  await page.goto(review);
  await openEdit(page, FIELD);
  const input = rows(page).first().locator('input[name$=".text"]');
  await input.fill(`Review rows refused ${REVIEW_ROWS_SHORTCODE}`);
  // No year row here (the one constraint typing can break), so invalidity is set directly.
  await input.evaluate((el) =>
    (el as HTMLInputElement).setCustomValidity("Not valid"),
  );
  await editDisclosure(page, FIELD).locator("> summary").click();
  await expect(editDisclosure(page, FIELD)).not.toHaveAttribute("open");

  await page.getByRole("button", { name: "Save review decisions" }).click();
  await expect(editDisclosure(page, FIELD)).toHaveAttribute("open", "");
  await expect(input, "the browser's message is shown on the input").toBeFocused();

  await page.goto(review);
  await expect(input).toHaveValue(edited);
});

test("Remove moves the focus to the row in its place, and to the Edit summary once no row is left", async ({
  page,
}) => {
  await page.goto(review);
  await openEdit(page, FIELD);
  const removes = page.locator(
    `#review-form fieldset#${FIELD} [formaction$="/remove"]`,
  );
  const firstText = () =>
    rows(page).first().locator('input[name$=".text"]').first();
  // Two answers in a row that give the focus to the same row: the second must move it again.
  await clickPosting(page, () =>
    page.locator(`#review-form [formaction$="/${FIELD}/add"]`).click(),
  );
  await clickPosting(page, () => removes.last().click());
  await expect(rows(page)).toHaveCount(submitted);
  await clickPosting(page, () => removes.first().click());
  await expect(rows(page)).toHaveCount(submitted - 1);
  await expect(firstText()).toBeFocused();

  for (let left = submitted - 2; left > 0; left--) {
    await clickPosting(page, () => removes.first().click());
    await expect(rows(page)).toHaveCount(left);
    await expect(
      rows(page).first().locator('input[name$=".text"]').first(),
    ).toBeFocused();
  }
  await clickPosting(page, () => removes.first().click());
  await expect(rows(page)).toHaveCount(0);
  await expect(editDisclosure(page, FIELD)).toHaveAttribute("open", "");
  await expect(editDisclosure(page, FIELD).locator("> summary")).toBeFocused();
});
