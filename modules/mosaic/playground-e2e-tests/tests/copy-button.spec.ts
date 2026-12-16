import { expect, type Page, test } from "@playwright/test";

// The copy button's inline handler, on the playground's labelled example, with a clipboard the
// test answers: every word it shows returns to "Copy" two seconds after the last click, and each
// outcome is written to a live region emptied first, so a repeated one is announced again.

const BASE_URL = "http://localhost:3000";

async function open(page: Page) {
  await page.clock.install();
  await page.addInitScript(() => {
    const w = window as unknown as { copyRefused: boolean; said: string[] };
    w.copyRefused = false;
    w.said = [];
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: () =>
          w.copyRefused
            ? Promise.reject(new Error("refused"))
            : Promise.resolve(),
      },
    });
  });
  await page.goto(`${BASE_URL}/copy-button`);
  const example = page.locator('[data-example-key="copy_button-labelled"]');
  const button = example.locator("button[data-copy-text]");
  await example.locator('[role="status"]').evaluate((status) => {
    const w = window as unknown as { said: string[] };
    new MutationObserver(() => w.said.push(status.textContent ?? "")).observe(
      status,
      {
        childList: true,
        characterData: true,
        subtree: true,
      },
    );
  });
  return { button, label: button.locator("[data-copy-label]") };
}

const refuse = (page: Page, refused: boolean) =>
  page.evaluate((r) => {
    (window as unknown as { copyRefused: boolean }).copyRefused = r;
  }, refused);

const said = (page: Page) =>
  page.evaluate(() => (window as unknown as { said: string[] }).said);

test("a second refused copy is announced again and the word returns to Copy", async ({
  page,
}) => {
  const { button, label } = await open(page);
  await refuse(page, true);

  await button.click();
  await expect(label).toHaveText("Copy failed");
  await page.clock.runFor(200);
  await button.click();
  await expect(label).toHaveText("Copy failed");
  await page.clock.runFor(200);
  await expect
    .poll(() => said(page))
    .toEqual(["Copy failed", "", "Copy failed"]);

  await page.clock.runFor(2100);
  await expect(label).toHaveText("Copy");
});

test("a refusal within two seconds of a success keeps its word for two seconds", async ({
  page,
}) => {
  const { button, label } = await open(page);

  await button.click();
  await expect(label).toHaveText("Copied");
  await page.clock.runFor(1000);

  await refuse(page, true);
  await button.click();
  await expect(label).toHaveText("Copy failed");

  await page.clock.runFor(1500);
  await expect(label).toHaveText("Copy failed");
  await page.clock.runFor(600);
  await expect(label).toHaveText("Copy");
});
