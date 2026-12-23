import { expect, type Page, test } from "@playwright/test";

import { DEPOSITOR_STATE, ENTER_SHORTCODE } from "../playwright.config";

test.use({ storageState: DEPOSITOR_STATE });

const sectionPath = (section: string) =>
  `/editor/projects/${ENTER_SHORTCODE}/sections/${section}`;

/** Rows of a repeatable field; see `row-controls.spec.ts` for why the child combinators. */
const rowCount = (page: Page, field: string) =>
  page
    .locator(`fieldset#${field} > ol.repeatable-rows > li.repeatable-row`)
    .count();

/** Each input renders above `field`'s first row control, which Enter would otherwise press. */
const CASES = [
  { section: "overview", input: "name", field: "alternativeNames" },
  { section: "dataset", input: "dataPublicationYear", field: "keywords" },
  {
    section: "publications",
    input: "publications.r0.pid",
    field: "publications",
  },
];

for (const { section, input, field } of CASES) {
  test(`${section}: Enter in ${input} saves and keeps every ${field} row`, async ({
    page,
  }) => {
    await page.goto(sectionPath(section));
    const before = await rowCount(page, field);
    expect(before, `${field} needs a row for Enter to lose`).toBeGreaterThan(0);

    const posted = page.waitForRequest(
      (request) =>
        request.method() === "POST" &&
        new URL(request.url()).pathname.startsWith(sectionPath(section)),
    );
    await page.locator(`main [name="${input}"]`).press("Enter");
    const request = await posted;

    expect(
      new URL(request.url()).pathname,
      "Enter posted a row control's URL instead of the section's save",
    ).toBe(sectionPath(section));
    expect((await request.response())?.ok()).toBe(true);

    await page.goto(sectionPath(section));
    await expect(page.locator(`main [name="${input}"]`)).toBeAttached();
    expect(await rowCount(page, field), `a ${field} row was lost`).toBe(before);
  });
}
