# Judging a Report

A report says an edition prints, searches or snippets wrongly; this page is
the procedure that decides whether it is a DaTEI defect, under "A defect
reproduces with correct TEI and the default configuration" in
[`CONTEXT.md`](../../../areas/access/datei/CONTEXT.md).

## The procedure

1. Write the case twice.
   - **As reported**: the fragment as the edition has it.
   - **Correctly encoded**: the same content as TEI P5 means it (see
     [The TEI DaTEI Relies On](tei.md) and "What DaTEI expects of the encoding" in
     [Whitespace](whitespace.md)).
2. Give each case its own words, so a search tells the two apart.
3. Reproduce both with the **Default configuration** (see
   [`CONTEXT.md`](../../../areas/access/datei/CONTEXT.md)): one published
   view over the case, and nothing set for the topic under report. What
   counts as set:
   - for search and snippets: the search profile (`search_profile`) and any
     realisation declaration (`[[project.realisation]]`);
   - for rendering: the view's whitespace rules, its edited styles, and any
     realisation declaration with its levels;
   - for whitespace: the `content_model` classes, overrides under
     `[project.whitespace_config]`, and `honour_xml_space = false`.

   A whitespace report reads all three outputs, so for whitespace nothing in
   any of these lists is set. This list is the owner of what "set" means;
   the glossary entry and [Whitespace](whitespace.md) point here.
4. Compare three outputs for each case: the search index, the snippets, the
   rendered unit. Say which one shows the report. The index and snippets
   are described in [Search strings and the search index](search-index.md)
   and its [Snippets](search-index.md#snippets) section.

## Means of reproduction

Both cases go into a test, modelled on `whitespace_follows_tei`
(`areas/access/datei/store-build/tests/ir_whitespace_tei.rs`) for the
correct case's load-time gaps. A case needs no edition files and no running
server; each test builds a read model from a TEI string.

- **Load, index, search and snippets**: `datei-store-build` tests. The
  `bound`, `finish`, `entries_with` and `marked` helpers of
  `areas/access/datei/store-build/tests/search_query_snippets.rs` show the
  steps. `bound` calls `support::choices_as_readings`
  (`areas/access/datei/store-build/testing/support.rs`), which writes a
  realisation declaration, so it is not the default configuration: a
  default-configuration case drops that call.
- **The rendered unit**: a `datei-server` test. In
  `areas/access/datei/server/tests/no_chunking.rs`, `fixture()` builds a
  read model from TEI constants and publishes the view, and `Fixture::render`
  renders a unit through `RenderExt`
  (`areas/access/datei/server/tests/support/render.rs`). Together they are
  the model; a case replaces the constants.

## Verdicts

| What the two cases show | Verdict |
|---|---|
| The correct case is right; the reported case shows the report | The cause is the edition's encoding or configuration. Show the correct encoding. DaTEI does not change. |
| The correct case is wrong too | A DaTEI defect. State the correct case, the expected and the actual result, and where it fails: the index, the snippet or the rendering. It lands with a regression test of the correct case, failing before the fix and passing after it. |
| Neither case shows it | Not reproduced. It needs the exact fragment and the configuration. |
| The behaviour is one DaTEI does not offer | A feature, not a defect: "Features are generic" in [`CONTEXT.md`](../../../areas/access/datei/CONTEXT.md). |

## Golden tests

A test that pins a commitment is no fix for a report: see "A defect
reproduces with correct TEI and the default configuration" in
[`CONTEXT.md`](../../../areas/access/datei/CONTEXT.md).
