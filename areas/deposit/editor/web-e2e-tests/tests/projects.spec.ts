import { type Browser, expect, type Page, test } from "@playwright/test";

import {
  DEPOSITOR_SHORTCODES,
  DEPOSITOR_STATE,
  RDU_STATE,
  REMOVED_SHORTCODE,
  SUBMITTED_CREATED_SHORTCODE,
} from "../playwright.config";
import { appendAgent, cards, openRoles } from "./support/agents";
import { LOCKED } from "./support/review";

test.use({ storageState: RDU_STATE });

/** Published, and assigned to no depositor, so a create that went through would touch no spec's project. */
const PUBLISHED_SHORTCODE = "0813";

async function postNewProject(
  page: Page,
  shortcode: string,
  name: string,
): Promise<void> {
  await page.goto("/editor/projects/new");
  await page.getByLabel("Shortcode", { exact: true }).fill(shortcode);
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page
    .locator("main")
    .getByRole("button", { name: "Create project" })
    .click();
}

async function createProject(page: Page, shortcode: string): Promise<void> {
  await postNewProject(
    page,
    shortcode,
    `Created by the E2E suite ${shortcode}`,
  );
  // A retry finds the project already created; that refusal is the only other outcome.
  if (!page.url().includes(`/editor/projects/${shortcode}/sections/`)) {
    await expect(page.locator("main")).toContainText(
      `Project ${shortcode} has already been created.`,
    );
  }
}

/** `shortcode`'s row under New projects on RDU's `/editor/projects`, which the caller has loaded. */
const createdRow = (page: Page, shortcode: string) =>
  page
    .getByRole("table", { name: "Projects created in the editor" })
    .locator("tr", {
      has: page.getByRole("link", { name: shortcode, exact: true }),
    });

const removeLink = (page: Page, shortcode: string) =>
  page.getByRole("link", { name: `Remove project ${shortcode}` });

async function expectNotCreated(page: Page, shortcode: string): Promise<void> {
  await page.goto("/editor/projects");
  await expect(
    createdRow(page, shortcode),
    `${shortcode} is listed under New projects`,
  ).toHaveCount(0);
}

/**
 * As the shared depositor, answer every field a created project needs before it
 * can be submitted, and submit it.
 *
 * Each section ends on Save draft, awaited by its own POST and notice, so no
 * autosave is left in flight when the next section loads. The submit's notice
 * is the outcome: a field a save lost refuses the submit instead.
 */
async function submitComplete(browser: Browser, shortcode: string) {
  const context = await browser.newContext({ storageState: DEPOSITOR_STATE });
  try {
    const page = await context.newPage();
    const main = page.locator("main");
    const open = (section: string) =>
      page.goto(`/editor/projects/${shortcode}/sections/${section}`);
    const add = async (field: string) => {
      await page.locator(`button[formaction$="/fields/${field}/add"]`).click();
      await expect(
        page.locator(`[name^="${field}.r0."]`).first(),
        `Add did not add a row to ${field}`,
      ).toBeAttached();
    };
    const save = async () => {
      const saved = page.waitForResponse(
        (r) =>
          r.request().method() === "POST" && r.url().includes("/sections/"),
      );
      await main.getByRole("button", { name: "Save draft" }).click();
      const response = await saved;
      expect(response.ok(), `Save draft answered ${response.status()}`).toBe(
        true,
      );
      await expect(main).toContainText("Draft saved");
    };

    await open("overview");
    // A retry finds the project already submitted, and its form locked.
    if ((await main.getByText(LOCKED).count()) > 0) {
      return;
    }
    await page.fill('[name="shortDescription"]', "A created project.");
    await page.fill('[name="description.en"]', "A created project, submitted.");
    await page.check('[name="status"][value="Ongoing"]');
    await page.fill('[name="startDate"]', "2020-01-01");
    await save();

    await open("dataset");
    for (const field of [
      "keywords",
      "disciplines",
      "temporalCoverage",
      "spatialCoverage",
    ]) {
      await add(field);
    }
    await page.fill('[name="keywords.r0.text"]', "Archive");
    await page.selectOption('[name="keywords.r0.lang"]', "en");
    await page.check('[name="disciplines.r0.kind"][value="text"]');
    await page.fill('[name="disciplines.r0.text.en"]', "History");
    // A label the date table resolves: an unresolved period refuses the submit.
    await page.check('[name="temporalCoverage.r0.kind"][value="text"]');
    await page.fill('[name="temporalCoverage.r0.text.en"]', "16th Century");
    await page.selectOption('[name="spatialCoverage.r0.ref.type"]', "URL");
    await page.fill(
      '[name="spatialCoverage.r0.ref.url"]',
      "https://www.geonames.org/2657896",
    );
    await page.fill('[name="spatialCoverage.r0.ref.label"]', "Zurich");
    await save();

    await open("contributors");
    await appendAgent(page, "attributions");
    const card = cards(page, "attributions").first();
    await openRoles(card);
    await card
      .locator('input[type="checkbox"][value="Project Member"]')
      .check();
    await save();

    await open("access");
    await page.selectOption(
      '[name="accessRights.accessRights"]',
      "Full Open Access",
    );
    await page.check('[name="funding.kind"][value="text"]');
    await page.fill('[name="funding.text"]', "No funding");
    await save();

    await main.getByRole("button", { name: "Submit for review" }).click();
    await expect(
      main,
      "the setup's draft did not pass every submit gate",
    ).toContainText("Sent to RDU");
  } finally {
    await context.close();
  }
}

test("the depositor's list holds its assigned projects and no other", async ({
  browser,
}) => {
  const context = await browser.newContext({ storageState: DEPOSITOR_STATE });
  try {
    const page = await context.newPage();
    await page.goto("/editor/projects");
    const listed = (
      await page
        .getByRole("table", { name: "The projects assigned to your account" })
        .getByRole("link")
        .allInnerTexts()
    ).map((text) => text.trim());

    const assigned: readonly string[] = DEPOSITOR_SHORTCODES;
    // The `E2E` codes are not in the data set: listed only once RDU has created
    // them, which this run may not have done yet.
    const published = assigned.filter((code) => !code.startsWith("E2E"));
    expect(
      listed.filter((code) => !assigned.includes(code)),
      "listed, but not assigned to the depositor",
    ).toEqual([]);
    expect(
      published.filter((code) => !listed.includes(code)),
      "published and assigned, but not listed",
    ).toEqual([]);
  } finally {
    await context.close();
  }
});

test("a malformed shortcode is refused on the form and creates nothing", async ({
  page,
}) => {
  const malformed = "08-1";
  await postNewProject(page, malformed, "Malformed shortcode");

  await expect(page).toHaveURL(/\/editor\/projects\/new$/);
  const shortcode = page.getByLabel("Shortcode", { exact: true });
  await expect(shortcode).toHaveAttribute("aria-invalid", "true");
  // "only": the field's hint also says "letters and digits".
  await expect(shortcode).toHaveAccessibleDescription(
    /only letters and digits/,
  );
  await expectNotCreated(page, malformed);
});

test("a published shortcode is refused and creates nothing", async ({
  page,
}) => {
  await postNewProject(page, PUBLISHED_SHORTCODE, "Published shortcode");

  await expect(page).toHaveURL(/\/editor\/projects\/new$/);
  await expect(page.locator("main")).toContainText(
    `Project ${PUBLISHED_SHORTCODE} is already published.`,
  );
  await expectNotCreated(page, PUBLISHED_SHORTCODE);
});

test.describe("removing a created project", () => {
  // The second test removes the project the first one creates.
  test.describe.configure({ mode: "serial" });

  test("Cancel on its remove page keeps it listed", async ({ page }) => {
    const shortcode = REMOVED_SHORTCODE;
    await createProject(page, shortcode);

    await page.goto("/editor/projects");
    await removeLink(page, shortcode).click();
    await page.locator("main").getByRole("link", { name: "Cancel" }).click();

    await expect(page).toHaveURL(/\/editor\/projects$/);
    await expect(createdRow(page, shortcode)).toHaveCount(1);
  });

  test("Remove project unlists it and its remove page answers 404", async ({
    page,
  }) => {
    const shortcode = REMOVED_SHORTCODE;

    await page.goto("/editor/projects");
    await removeLink(page, shortcode).click();
    await page
      .locator("main")
      .getByRole("button", { name: "Remove project" })
      .click();

    await expect(page).toHaveURL((url) => url.pathname === "/editor/projects");
    await expect(page.locator("main")).toContainText(
      `Project ${shortcode} removed.`,
    );
    await expect(createdRow(page, shortcode)).toHaveCount(0);
    const remove = await page.goto(`/editor/projects/${shortcode}/remove`);
    expect(remove?.status()).toBe(404);
  });
});

test("a created project holding a submission shows it is submitted and offers no removal", async ({
  page,
  browser,
}) => {
  const shortcode = SUBMITTED_CREATED_SHORTCODE;
  await createProject(page, shortcode);
  await submitComplete(browser, shortcode);

  await page.goto("/editor/projects");
  await expect(createdRow(page, shortcode)).toContainText(
    "Submitted or approved",
  );
  await expect(removeLink(page, shortcode)).toHaveCount(0);
});
