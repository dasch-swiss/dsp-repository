import {
  type Browser,
  expect,
  type Locator,
  type Page,
  test,
} from "@playwright/test";

import {
  RDU_STATE,
  RDU2_STATE,
  TAKEOVER_SHORTCODE,
} from "../playwright.config";
import {
  claimReview,
  decision,
  formPost,
  submitAs,
} from "./support/review";

// A retry would rerun the group against the state the failed attempt left.
test.describe.configure({ mode: "serial", retries: 0 });

test.use({ storageState: RDU_STATE });

const review = `/editor/review/${TAKEOVER_SHORTCODE}`;

const HELD_ELSEWHERE = "Somebody else is reviewing this";
const heldBy = (name: string) => `${name} picked this submission up`;

async function asReviewerB(
  browser: Browser,
  act: (page: Page) => Promise<void>,
) {
  const context = await browser.newContext({ storageState: RDU2_STATE });
  try {
    await act(await context.newPage());
  } finally {
    await context.close();
  }
}

// On a fresh load, no "somebody else" banner; a decision control is the premise,
// since an error page holds no banner either.
async function expectHeldByViewer(page: Page) {
  await page.goto(review);
  const main = page.locator("main");
  await expect(decision(page, "Name", "Accept")).toBeVisible();
  await expect(main).not.toContainText(HELD_ELSEWHERE);
}

test("a second reviewer opening a claimed review is told rdu has it, and rdu is not", async ({
  browser,
  page,
}) => {
  await submitAs(browser, TAKEOVER_SHORTCODE, (form) =>
    form
      .locator('input[name="name"]')
      .fill(`Takeover name ${TAKEOVER_SHORTCODE}`),
  );
  await claimReview(page, TAKEOVER_SHORTCODE);

  await asReviewerB(browser, async (second) => {
    await second.goto(review);
    const main = second.locator("main");
    await expect(main).toContainText(HELD_ELSEWHERE);
    await expect(main).toContainText(heldBy("rdu"));
  });
  await expectHeldByViewer(page);
});

test("after Take over the review, reviewer-b holds it and rdu is told so", async ({
  browser,
  page,
}) => {
  await asReviewerB(browser, async (second) => {
    await second.goto(review);
    await second
      .locator("main")
      .getByRole("button", { name: "Take over the review" })
      .click();
    // The take-over is a background post; its notice is the sign it landed.
    await expect(second.locator("main")).toContainText(
      "You are now reviewing this submission.",
    );
    await expectHeldByViewer(second);
  });

  await page.goto(review);
  await expect(page.locator("main")).toContainText(heldBy("reviewer-b"));
});

// Enter presses the form's hidden save, the one save a reviewer has while somebody else holds
// the submission; like the take-over, it claims it.
async function saveWithEnter(page: Page, radio: Locator) {
  const saved = formPost(page, review);
  await radio.press("Enter");
  expect((await saved).ok(), "Enter's save was answered").toBe(true);
}

test("a change by a reviewer who does not hold it is not autosaved, and Enter saves and claims it", async ({
  browser,
  page,
}) => {
  await page.goto(review);
  await expect(page.locator("main")).toContainText(heldBy("reviewer-b"));
  const autosaved = page
    .waitForRequest(
      (r) => r.method() === "POST" && new URL(r.url()).pathname === review,
      { timeout: 2_500 },
    )
    .then(
      () => true,
      () => false,
    );
  await decision(page, "Name", "Accept").check();
  expect(await autosaved, "past the 1 s debounce, nothing was posted").toBe(
    false,
  );
  await saveWithEnter(page, decision(page, "Name", "Accept"));
  await expectHeldByViewer(page);
  await expect(decision(page, "Name", "Accept")).toBeChecked();

  await asReviewerB(browser, async (second) => {
    await second.goto(review);
    await expect(second.locator("main")).toContainText(heldBy("rdu"));
    await decision(second, "Name", "Revert").check();
    await saveWithEnter(second, decision(second, "Name", "Revert"));
  });

  await page.goto(review);
  await expect(decision(page, "Name", "Revert")).toBeChecked();
  await expect(page.locator("main")).toContainText(heldBy("reviewer-b"));
});

// Last: rdu takes the review back, so no later test may expect reviewer-b to
// hold it.
test("Take over the review tells the new holder they are now reviewing it", async ({
  page,
}) => {
  await page.goto(review);
  const main = page.locator("main");
  await main.getByRole("button", { name: "Take over the review" }).click();
  await expect(main).toContainText("You are now reviewing this submission.");
});
