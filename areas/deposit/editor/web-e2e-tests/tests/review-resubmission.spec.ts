import { expect, type Page, test } from "@playwright/test";

import { RDU_STATE, RESUBMISSION_SHORTCODE } from "../playwright.config";
import {
  approve,
  claimReview,
  decision,
  editDisclosure,
  fieldNote,
  noteDisclosure,
  openEdit,
  saveDecisions,
  submitAs,
} from "./support/review";

// A retry would rerun the group against the state the failed attempt left.
test.describe.configure({ mode: "serial", retries: 0 });

test.use({ storageState: RDU_STATE });

const CODE = RESUBMISSION_SHORTCODE;
const review = `/editor/review/${CODE}`;

/** The disclosure holding the rows whose Accept the resubmission carried over. */
const carried = (page: Page) => page.locator("#review-carried");

test("RDU accepts Name and sends Short description back with a note", async ({
  browser,
  page,
}) => {
  await submitAs(browser, CODE, async (form) => {
    await form.locator('input[name="name"]').fill(`Resubmission name ${CODE}`);
    await form
      .locator('[name="shortDescription"]')
      .fill(`Resubmission first try ${CODE}`);
  });
  await claimReview(page, CODE);
  await decision(page, "Name", "Accept").check();
  await decision(page, "Short description", "Needs change").check();
  // The autosave's answer opens the note of a field marked Needs change.
  await expect(noteDisclosure(page, "shortDescription")).toHaveAttribute(
    "open",
    "",
  );
  await fieldNote(page, "Short description").fill("Say what the project is");
  await saveDecisions(page);

  await page
    .locator("main")
    .getByRole("button", { name: "Request changes", exact: true })
    .click();
  await page.getByRole("button", { name: "Yes, request changes" }).click();
  await expect(
    page.getByRole("heading", { name: "Returned to the depositor", level: 1 }),
  ).toBeVisible();
});

test("after the depositor fixes Short description and resubmits, the review has one field to review and Name accepted apart", async ({
  browser,
  page,
}) => {
  await submitAs(browser, CODE, (form) =>
    form
      .locator('[name="shortDescription"]')
      .fill(`Resubmission fixed ${CODE}`),
  );
  await claimReview(page, CODE);

  const main = page.locator("main");
  await expect(main).toContainText("1 accepted · 1 to review of 2 changes");
  await expect(carried(page)).not.toHaveAttribute("open");
  await expect(carried(page).locator("> summary")).toHaveText(
    "Accepted in the previous round (1)",
  );
  await expect(carried(page).locator("#review-name-label")).toBeAttached();
  await expect(
    page.locator("#review-shortDescription-label").locator(".."),
  ).toContainText("Changed since the last round");
});

test("an invalid value in a carried row's closed Edit opens the Edit and the carried rows' group", async ({
  page,
}) => {
  await page.goto(review);
  await carried(page).locator("> summary").click();
  await openEdit(page, "name");
  const input = page.locator('#review-form input[name="name"]');
  // No constraint typing can break on Name, so invalidity is set directly.
  await input.evaluate((el) =>
    (el as HTMLInputElement).setCustomValidity("Not valid"),
  );
  await editDisclosure(page, "name").locator("> summary").click();
  await carried(page).locator("> summary").click();
  await expect(carried(page)).not.toHaveAttribute("open");

  await decision(page, "Short description", "Accept").check();
  await expect(carried(page)).toHaveAttribute("open", "");
  await expect(editDisclosure(page, "name")).toHaveAttribute("open", "");
  await expect(
    input,
    "the browser's message is shown on the input",
  ).toBeFocused();
});

test("approve succeeds once the one field to review is decided", async ({
  page,
}) => {
  await page.goto(review);
  await decision(page, "Short description", "Accept").check();
  await saveDecisions(page);
  await approve(page);
  await expect(
    page.getByRole("heading", { name: "Approved", level: 1 }),
  ).toBeVisible();
});
