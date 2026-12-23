import * as fs from "node:fs";
import * as path from "node:path";
import { box, expectCount, KITES, order, search } from "../support/kites";
import { expect, test } from "../support/test";

const VALIDATE_RS = path.resolve(__dirname, "../../../core/src/validate.rs");

function refusedFacetNames(): string[] {
  const source = fs.readFileSync(VALIDATE_RS, "utf8");
  const list = source.match(
    /const RESERVED_FACET_PROPERTIES: &\[&str\] = &\[([^\]]*)\]/,
  );
  return [...(list?.[1] ?? "").matchAll(/"([^"]+)"/g)].map((name) => name[1]);
}

test.use({ trace: "off" });

test("every property the scripts read on the browse form is refused as a facet's name", async ({
  page,
}) => {
  await page.addInitScript(() => {
    const read = new Set<string>();
    Object.assign(window, { readOnTheForm: read });
    for (const { prototype } of [
      HTMLFormElement,
      HTMLElement,
      Element,
      Node,
      EventTarget,
    ]) {
      for (const [name, property] of Object.entries(
        Object.getOwnPropertyDescriptors(prototype),
      )) {
        if (name === "constructor") continue;
        const { get, value } = property;
        const note = function (this: unknown) {
          if (this instanceof HTMLFormElement) read.add(name);
          return get ? get.call(this) : value;
        };
        Object.defineProperty(prototype, name, {
          configurable: true,
          enumerable: property.enumerable,
          get: note,
          set: property.set,
        });
      }
    }
  });
  await page.goto(KITES);

  await box(page, "Delta").click();
  await expectCount(page, "10 of 30 kites");
  await search(page).pressSequentially("silk");
  await expectCount(page, "5 of 30 kites");
  await order(page).click();
  await page.getByRole("button", { name: "By span" }).click();
  await expect(order(page)).toHaveAccessibleName("Order: By span");
  await page.getByRole("button", { name: "Clear search" }).click();
  await expectCount(page, "10 of 30 kites");

  const read = await page.evaluate(() => [
    ...(window as unknown as { readOnTheForm: Set<string> }).readOnTheForm,
  ]);
  expect(read).toContain("elements");
  expect(read).toContain("checkValidity");
  const refused = refusedFacetNames();
  expect(read.filter((name) => !refused.includes(name))).toEqual([]);
});
