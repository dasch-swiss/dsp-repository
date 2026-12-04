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
 * YAML header insta writes above it. The snapshot tests that a spec serves say so in their doc
 * comment; a renamed one fails here.
 */
export function compoundViewerSnapshot(name: string): string {
  return snapshotBody(
    "compound_viewer",
    `compound_viewer_${name}`,
    /^<article class="compound-viewer[^"]*page"/,
  );
}

/**
 * The record viewer's column of `cpe-components`' insta snapshot `snapshot_render_media_viewer_<name>`
 * (`media.rs`), without the YAML header; the same rule as above.
 */
export function mediaViewerSnapshot(name: string): string {
  return snapshotBody(
    "media",
    `render_media_viewer_${name}`,
    /^<div id="record-figure"[^>]*class="rv-col page"/,
  );
}

function snapshotBody(module: string, test: string, root: RegExp): string {
  const file = path.join(
    SNAPSHOTS,
    `cpe_components__component__${module}__tests__snapshot_${test}.snap`,
  );
  expect(
    fs.existsSync(file),
    `snapshot_${test} is rendered by ${module}.rs's tests`,
  ).toBe(true);
  const body = fs
    .readFileSync(file, "utf8")
    .replace(/^---\n[\s\S]*?\n---\n/, "")
    .trimEnd();
  expect(body, `${test} holds the component's root`).toMatch(root);
  return body;
}
