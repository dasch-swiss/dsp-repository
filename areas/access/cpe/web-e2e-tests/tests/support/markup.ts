import * as fs from "node:fs";
import * as path from "node:path";
import { expect } from "@playwright/test";

/** CPE's stylesheets, in the order `cpe-web`'s `document_head` links them; keep the two in step. */
export const STYLESHEETS = [
  "tokens",
  "shell",
  "editorial",
  "record",
  "grid",
  "media",
  "incunabula",
];

const SNAPSHOTS = path.resolve(
  __dirname,
  "../../../components/src/component/snapshots",
);

/**
 * The article of `cpe-components`' insta snapshot `snapshot_compound_viewer_<name>`, without the
 * YAML header insta writes above it. The snapshot tests in `compound_viewer.rs` that a spec
 * serves say so in their doc comment; a renamed one fails here.
 */
export function compoundViewerSnapshot(name: string): string {
  const file = path.join(
    SNAPSHOTS,
    `cpe_components__component__compound_viewer__tests__snapshot_compound_viewer_${name}.snap`,
  );
  expect(
    fs.existsSync(file),
    `snapshot_compound_viewer_${name} is rendered by compound_viewer.rs's tests`,
  ).toBe(true);
  const body = fs
    .readFileSync(file, "utf8")
    .replace(/^---\n[\s\S]*?\n---\n/, "")
    .trimEnd();
  expect(body, `${name} holds the viewer's article`).toMatch(
    /^<article class="compound-viewer[^"]*page"/,
  );
  return body;
}
