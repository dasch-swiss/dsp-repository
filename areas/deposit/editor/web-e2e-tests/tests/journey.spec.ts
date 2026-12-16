import { expect, test } from "@playwright/test";

import {
  CREATED_SHORTCODE,
  DEPOSITOR_STATE,
  JOURNEY_SHORTCODE,
  RDU_STATE,
} from "../playwright.config";

// One ordered journey across two roles, so the steps share the record's state.
test.describe.configure({ mode: "serial" });

const OVERVIEW = `/editor/projects/${JOURNEY_SHORTCODE}/sections/overview`;
const EDITED_NAME = `Edited by the E2E suite ${JOURNEY_SHORTCODE}`;

test.describe("edit, submit, review, approve", () => {
  test("a depositor edits and submits", async ({ browser }) => {
    const context = await browser.newContext({ storageState: DEPOSITOR_STATE });
    try {
      const page = await context.newPage();
      await page.goto(OVERVIEW);

      await page.fill('input[name="name"]', EDITED_NAME);
      await page.getByRole("button", { name: "Save draft" }).click();

      // The edit has to survive a fresh GET, not just the re-render.
      await page.goto(OVERVIEW);
      await expect(page.locator('input[name="name"]')).toHaveValue(EDITED_NAME);

      await page.getByRole("button", { name: "Submit for review" }).click();

      // Submitting locks the form: the name is no longer an editable input.
      await page.goto(OVERVIEW);
      await expect
        .poll(() => page.locator('input[name="name"]').count(), {
          message: "the form is still editable after Submit for review",
        })
        .toBe(0);
    } finally {
      await context.close();
    }
  });

  test("RDU finds it in the queue and approves it", async ({ browser }) => {
    const context = await browser.newContext({ storageState: RDU_STATE });
    try {
      const page = await context.newPage();

      await page.goto("/editor/review");
      const queue = page.locator("main");
      await expect(
        queue,
        "the submission is not in the review queue",
      ).toContainText(JOURNEY_SHORTCODE);

      // The queue's action is a control, not a link — a review is claimed by
      // posting, because starting one changes state. Scoped to this project's
      // row rather than `.first()`: `status.spec.ts` also leaves a submission
      // pending, and whichever sorts first is not necessarily this one.
      await page
        .locator("tr", { hasText: JOURNEY_SHORTCODE })
        .getByRole("button", { name: /start review/i })
        .click();
      await expect(page).toHaveURL(
        new RegExp(`/editor/review/${JOURNEY_SHORTCODE}`),
      );

      const acceptAll = page.getByRole("button", { name: /accept all/i });
      if ((await acceptAll.count()) > 0) {
        await acceptAll.first().click();
      }

      await page
        .getByRole("button", { name: "Approve", exact: true })
        .first()
        .click();
      // Approving is a two-step confirmation, deliberately.
      await page.getByRole("button", { name: "Yes, approve" }).click();

      await expect
        .poll(
          async () =>
            ((await page.locator("main").textContent()) ?? "").includes(
              "Approved",
            ),
          {
            message:
              "the record does not read as Approved after the confirmation",
          },
        )
        .toBe(true);
    } finally {
      await context.close();
    }
  });
});

test.describe("RDU creates a project, a depositor edits it", () => {
  const createdName = "Created by the E2E suite";

  test("RDU creates it and lands on its overview", async ({ browser }) => {
    const code = CREATED_SHORTCODE;
    const context = await browser.newContext({ storageState: RDU_STATE });
    try {
      const page = await context.newPage();
      await page.goto("/editor/projects");
      await page.getByRole("link", { name: "Create a project" }).click();
      await page.getByLabel("Shortcode", { exact: true }).fill(code);
      await page.getByLabel("Name", { exact: true }).fill(createdName);
      await page
        .locator("main")
        .getByRole("button", { name: "Create project" })
        .click();

      // A retry finds the project already created; that refusal is the only other outcome.
      const created = page.url().includes(`/editor/projects/${code}/sections/`);
      if (!created) {
        await expect(page.locator("main")).toContainText(
          "has already been created",
        );
        await page.goto(`/editor/projects/${code}/sections/overview`);
      }
      await expect(page.locator("h1")).toContainText(createdName);

      await page.goto("/editor/projects");
      await expect(
        page.locator("tr", { hasText: code }),
        "the created project is not listed under New projects",
      ).toContainText(createdName);
    } finally {
      await context.close();
    }
  });

  test("the depositor sees it and saves a change", async ({ browser }) => {
    const code = CREATED_SHORTCODE;
    const context = await browser.newContext({ storageState: DEPOSITOR_STATE });
    try {
      const page = await context.newPage();
      await page.goto("/editor/projects");
      const row = page.locator("tr", { hasText: code });
      await expect(row).toContainText("Not published yet");
      await expect(row).toContainText("Draft");

      await row.getByRole("link", { name: code }).click();
      await expect(page).toHaveURL(
        new RegExp(`/editor/projects/${code}/sections/overview`),
      );
      const edited = `${createdName}, edited`;
      await page.fill('input[name="name"]', edited);
      await page.getByRole("button", { name: "Save draft" }).click();

      await page.goto(`/editor/projects/${code}/sections/overview`);
      await expect(page.locator('input[name="name"]')).toHaveValue(edited);
    } finally {
      await context.close();
    }
  });
});
