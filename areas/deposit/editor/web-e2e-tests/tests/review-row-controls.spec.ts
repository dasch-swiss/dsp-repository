import { expect, type Page, test } from "@playwright/test";

import { RDU_STATE, REVIEW_ROWS_SHORTCODE } from "../playwright.config";
import {
  claimReview,
  decision,
  editDisclosure,
  formPost,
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
  await saveDecisions(page);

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
  const saved = formPost(page, review);
  await rows(page).first().locator('input[name$=".text"]').press("Enter");
  await saved;

  await expect(rows(page)).toHaveCount(submitted);
  await page.goto(review);
  await expect(rows(page)).toHaveCount(submitted);
});

test("a change made just before Remove is saved after Remove's answer, without the removed row", async ({
  page,
}) => {
  await page.goto(review);
  await openEdit(page, FIELD);
  const before = await rows(page).count();
  expect(
    before,
    "the premise: a row to remove and one to keep",
  ).toBeGreaterThan(1);

  // Remove's answer is held back past the autosave's debounce, which is when an autosave that
  // read the form before the answer morphed it would post the removed row back. The request
  // reaches the server at once; Playwright's fetch is cross-site to the CSRF control unless told.
  await page.route(
    (url) => url.pathname.endsWith("/remove"),
    async (route) => {
      const headers = await route.request().allHeaders();
      const response = await route.fetch({
        headers: { ...headers, "sec-fetch-site": "same-origin" },
      });
      await new Promise((resolve) => setTimeout(resolve, 2_000));
      await route.fulfill({ response });
    },
  );
  const last = rows(page).last();
  await last
    .locator('input[name$=".text"]')
    .fill(`Review rows typed ${REVIEW_ROWS_SHORTCODE}`);
  // The click blurs the input, so its `change` starts the autosave's debounce.
  await clickPosting(page, () =>
    last.locator('[formaction$="/remove"]').click(),
  );
  await expect(rows(page)).toHaveCount(before - 1);
  await page.unroute((url) => url.pathname.endsWith("/remove"));

  // The autosave held while Remove was in flight posts now, from the form Remove's answer left.
  await formPost(page, review);
  await page.goto(review);
  await expect(rows(page)).toHaveCount(before - 1);
});

test("an autosave with an invalid value in a closed Edit opens it, stores nothing, and the next valid change saves", async ({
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

  await decision(page, "Alternative names", "Accept").check();
  await expect(editDisclosure(page, FIELD)).toHaveAttribute("open", "");
  await expect(input, "the browser's message is shown on the input").toBeFocused();

  // Nothing was stored, read from a second page so this one keeps its state.
  const fresh = await page.context().newPage();
  await fresh.goto(review);
  await expect(rows(fresh).first().locator('input[name$=".text"]')).toHaveValue(
    edited,
  );
  await expect(
    decision(fresh, "Alternative names", "Accept"),
  ).not.toBeChecked();
  await fresh.close();

  // The refusal does not stop later autosaves: once the value is valid, a change saves again.
  await input.fill(edited);
  await input.evaluate((el) => (el as HTMLInputElement).setCustomValidity(""));
  const saved = formPost(page, review);
  await decision(page, "Alternative names", "Not reviewed yet").check();
  await saved;

  await page.goto(review);
  await expect(input).toHaveValue(edited);
  await expect(decision(page, "Alternative names", "Accept")).not.toBeChecked();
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
  const add = page.locator(`#review-form [formaction$="/${FIELD}/add"]`);
  // An earlier test stores a Remove: refill the field to the submitted count first.
  for (let n = await rows(page).count(); n < submitted; n++) {
    await clickPosting(page, () => add.click());
    const last = rows(page).last();
    await last
      .locator('input[name$=".text"]')
      .fill(`Review rows refilled ${n} ${REVIEW_ROWS_SHORTCODE}`);
    await last.locator("select").selectOption("en");
  }
  // Two answers in a row that give the focus to the same row: the second must move it again.
  await clickPosting(page, () => add.click());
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
