import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import type { Result } from "axe-core";
import { expect } from "./test";

function formatViolations(violations: Result[]): string {
  return violations
    .map((v, i) => {
      const nodes = v.nodes
        .map((n) => {
          const target = n.target.join(", ");
          const summary = n.failureSummary ?? "(no summary)";
          return `    - ${target}\n      ${summary.replace(/\n/g, "\n      ")}`;
        })
        .join("\n");
      return (
        `[${i + 1}] ${v.id} (${v.impact ?? "unknown impact"})\n` +
        `    ${v.help}\n` +
        `    ${v.helpUrl}\n` +
        `  Affected nodes:\n${nodes}`
      );
    })
    .join("\n\n");
}

/** WCAG 2.1 Level AA, which EU Directive 2019/882 (EAA) requires via EN 301 549. */
export async function expectNoViolations(page: Page) {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
    .analyze();

  const count = results.violations.length;
  expect(
    count,
    `${count} accessibility violation(s) found:\n\n${formatViolations(results.violations)}`,
  ).toBe(0);
}
