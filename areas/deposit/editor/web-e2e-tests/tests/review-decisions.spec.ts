import { expect, type Page, test } from "@playwright/test";

import { DECISIONS_SHORTCODE, RDU_STATE } from "../playwright.config";
import {
  approve,
  approvedRecord,
  claimReview,
  decision,
  editDisclosure,
  fieldNote,
  formPost,
  noteDisclosure,
  openEdit,
  saveDecisions,
  submitAs,
} from "./support/review";

// A retry would rerun the group against the state the failed attempt left.
test.describe.configure({ mode: "serial", retries: 0 });

test.use({ storageState: RDU_STATE });

const review = `/editor/review/${DECISIONS_SHORTCODE}`;

/** The in-place editor for Name, which posts under the field's own name. */
const nameEditor = (page: Page) =>
  page.locator('#review-form input[name="name"]');

/** The Name row's Submitted value as text: the reading under its caption, before any disclosure. */
const nameSubmitted = (page: Page) =>
  page.locator("#review-name-submitted + div > p");

/** Read by the first test, from the depositor's form before it is edited. */
let publishedShortDescription = "";
const substitute = `Decisions substitute ${DECISIONS_SHORTCODE}`;

test("the depositor submits a published project with Name and Short description changed", async ({
  browser,
}) => {
  await submitAs(browser, DECISIONS_SHORTCODE, async (form) => {
    const shortDescription = form.locator('[name="shortDescription"]');
    publishedShortDescription = await shortDescription.inputValue();
    await form
      .locator('input[name="name"]')
      .fill(`Decisions name ${DECISIONS_SHORTCODE}`);
    await shortDescription.fill(
      `Decisions short description ${DECISIONS_SHORTCODE}`,
    );
  });
});

test("Accept on Name and Revert on Short description survive a fresh load", async ({
  page,
}) => {
  await claimReview(page, DECISIONS_SHORTCODE);
  await decision(page, "Name", "Accept").check();
  await decision(page, "Short description", "Revert").check();
  await saveDecisions(page);

  await page.goto(review);
  await expect(decision(page, "Name", "Accept")).toBeChecked();
  await expect(decision(page, "Short description", "Revert")).toBeChecked();
});

test("from the keyboard, Name's Edit follows its decision, opens on Enter and leads into the input", async ({
  page,
}) => {
  await page.goto(review);
  await decision(page, "Name", "Accept").focus();
  await page.keyboard.press("Tab");
  const summary = editDisclosure(page, "name").locator("> summary");
  await expect(summary).toBeFocused();
  await expect(summary).toHaveAccessibleName(/Name/);

  await page.keyboard.press("Enter");
  await expect(editDisclosure(page, "name")).toHaveAttribute("open", "");
  await page.keyboard.press("Tab");
  await expect(nameEditor(page)).toBeFocused();
});

test("a changed decision is saved with no button pressed, and its badge and the tally follow it", async ({
  page,
}) => {
  await page.goto(review);
  const saved = formPost(page, review);
  await decision(page, "Name", "Not reviewed yet").check();
  await saved;

  await page.goto(review);
  const main = page.locator("main");
  await expect(decision(page, "Name", "Not reviewed yet")).toBeChecked();
  await expect(
    page.locator("#review-name-label").locator("xpath=.."),
  ).toContainText("Needs review");
  await expect(main).toContainText("1 to review");
});

test("Approve is refused while a change is not reviewed yet, and the project stays in the queue", async ({
  page,
}) => {
  await page.goto(review);
  await decision(page, "Name", "Not reviewed yet").check();
  await saveDecisions(page);

  await approve(page);
  await expect(page.locator("main")).toContainText(
    "Every change has to be decided before this can be approved.",
  );

  await page.goto("/editor/review");
  await expect(
    page
      .getByRole("table", { name: "Pending submissions" })
      .locator("tr", { hasText: DECISIONS_SHORTCODE }),
  ).toBeVisible();
});

test("text typed into Name's editor survives the autosave a decision change on Short description sets off", async ({
  page,
}) => {
  const typed = `Decisions typed ${DECISIONS_SHORTCODE}`;
  await page.goto(review);
  await openEdit(page, "name");
  const saved = formPost(page, review);
  await decision(page, "Short description", "Accept").check();
  // Typed within the debounce, so the autosave's answer morphs the page around it.
  await nameEditor(page).fill(typed);
  await saved;

  await expect(nameEditor(page)).toHaveValue(typed);
  await expect(nameEditor(page)).toBeFocused();
  await expect(editDisclosure(page, "name")).toHaveAttribute("open", "");

  await decision(page, "Short description", "Revert").check();
  await saveDecisions(page);
});

test("Enter in Name's editor saves and leaves every other decision as it was", async ({
  page,
}) => {
  await page.goto(review);
  await expect(decision(page, "Name", "Not reviewed yet")).toBeChecked();
  await openEdit(page, "name");
  const saved = formPost(page, review);
  await nameEditor(page).press("Enter");
  await saved;

  await page.goto(review);
  await expect(
    decision(page, "Name", "Not reviewed yet"),
    "Enter is not Accept all remaining",
  ).toBeChecked();
  await expect(decision(page, "Short description", "Revert")).toBeChecked();
});

test("Short description marked Needs change with a note keeps both through a reload", async ({
  page,
}) => {
  const note = `Decisions field note ${DECISIONS_SHORTCODE}`;
  await page.goto(review);
  await decision(page, "Short description", "Needs change").check();
  // The autosave's answer opens the note of a field marked Needs change.
  await expect(noteDisclosure(page, "shortDescription")).toHaveAttribute(
    "open",
    "",
  );
  await fieldNote(page, "Short description").fill(note);
  await saveDecisions(page);

  await page.goto(review);
  await expect(
    decision(page, "Short description", "Needs change"),
  ).toBeChecked();
  await expect(noteDisclosure(page, "shortDescription")).toHaveAttribute(
    "open",
    "",
  );
  await expect(fieldNote(page, "Short description")).toHaveValue(note);

  // Back to the revert the approval below commits.
  await decision(page, "Short description", "Revert").check();
  await saveDecisions(page);
});

test("an in-place edit of the accepted Name is saved with the decisions and read as text", async ({
  page,
}) => {
  await page.goto(review);
  await decision(page, "Name", "Accept").check();
  await openEdit(page, "name");
  await nameEditor(page).fill(substitute);
  await saveDecisions(page);

  await page.goto(review);
  await expect(decision(page, "Name", "Accept")).toBeChecked();
  await expect(page.locator("main")).toContainText("Accepted · edited");
  await expect(nameSubmitted(page)).toHaveText(substitute);
  await expect(
    editDisclosure(page, "name"),
    "the editor starts closed on a fresh load",
  ).not.toHaveAttribute("open");
  await expect(nameEditor(page)).toHaveValue(substitute);
});

test("the approved record holds the substitute for Name and the published Short description", async ({
  page,
  request,
}) => {
  await page.goto(review);
  await approve(page);
  await expect(
    page.getByRole("heading", { name: "Approved", level: 1 }),
  ).toBeVisible();

  const record = await approvedRecord(request, DECISIONS_SHORTCODE);
  expect(record?.project.name, "an accepted field ships the substitute").toBe(
    substitute,
  );
  expect(
    record?.project.shortDescription,
    "a reverted field ships the published value",
  ).toBe(publishedShortDescription);
});
