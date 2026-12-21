---
title: "refactor(datei): DaTEI's documentation and code name no caller or vendor"
type: refactor
date: 2026-12-21
author: "domsteinbach"
status: implemented
repository: dasch-swiss/dsp-repository
linear: DEV-8674
---

# refactor(datei): DaTEI's documentation and code name no caller or vendor

## Overview

DaTEI is the authority on what it is and does; any caller or vendor follows it. Its documentation, vocabulary, architecture map, ADR-0009 and code comments describe DaTEI through a caller in about 130 places: the Configurator, dsp-incubator, the incubator, `da-tei` and GUI vocabulary ("the style editor", "the Driving File tab"). This plan removes every such mention or restates the fact in DaTEI's own terms, defines DaTEI's own words for the surfaces those mentions described ("preview", "writable handle"), and fixes the wrong and outdated statements an inspection of the docs found on the way.

No behaviour changes. Code changes are comments, test names and test-local identifiers only.

## Problem Statement / Motivation

A doc that says what "the Configurator does" makes a tool outside the repository part of DaTEI's description: an agent reading it looks for behaviour that is not here, and a change to the outside tool silently makes DaTEI's docs wrong. Some mentions already are wrong: `chunks-two-layer.md` says nothing here calls `repopulate_layer_b` and "the Configurator does", while the Rebuild calls it for every view. DaTEI defines its configuration format (`ConfigDoc`, `datei.toml`) and reads it; who authors it is not DaTEI's concern.

## Proposed Solution

One rule, applied file by file: **name what DaTEI does, never who calls it.**

- A mention that only describes a caller goes.
- A real DaTEI fact stated in caller terms is restated: "the format the Configurator's `backup` writes" becomes "the `ConfigDoc` format, which DaTEI defines"; "the Configurator's preview" becomes "the preview" once `CONTEXT.md` defines it.
- A rule a caller was said to enforce is stated as DaTEI's own where DaTEI holds it (the non-nesting split rule; its enforcement is DEV-8672).
- GUI vocabulary for things DaTEI configures is restated as the configuration that sets it ("the Driving File tab's Column flow choice" becomes the body of the view's edited style rule that `edited_css_seed::set_column_flow` writes and `column_flow` reads back).

**DaTEI's own vocabulary.** `areas/access/datei/CONTEXT.md` gains two glossary entries:
- **Preview**: a render of a view's unit through the same functions the Presenter uses, read through a writable read-model handle instead of the served read model (`render_preview_fragment`, `LinkSurface::preview`, `preview_viewers`, the reproduction tool's `--dump-preview`). The identifiers keep their names.
- **Writable handle**: an `IrDb` opened for writing, as the Rebuild and the tests use it, against the read-only handle the Presenter serves from. "Admin" in comments, tests and test-local names becomes "writable handle".

The **Configurator** glossary entry goes. The TEI content-model table (`core/resources/tei-content-models.json`) stays as DaTEI's data; its description names no generator.

## Technical Considerations

- **ADR-0009 is rewritten in place** (`docs/adr/CLAUDE.md`): no amendment section. Its context, scope ("only the presenter and the rebuild move here"), facade comparison, rejected alternative, consequences paragraph and the "Not yet in code: the Configurator building against a vendored copy" line describe the incubator; the record keeps only DaTEI's decision. The "only the current configuration format" deviation still holds: the Rebuild reads `datei.toml` only in the current format (`ensure_versions` in `store/src/ir/config_doc.rs`), against ADR-0012's "version N and N-1"; `convert_config` (`store-build/src/ir/convert_config.rs`) is a library function a caller runs, not part of the Rebuild. What is stale is its wording ("the format the Configurator writes") and its end condition ("ends with a second DaTEI project", while two exist). The rewrite states the deviation in DaTEI's terms and drops the end condition that has passed; a new end condition is the owner's to name (Human Actions). The commit body says what the record decided before and why it changed (`docs/src/git-conventions.md`, "History lives in git").
- **`CONTEXT.md` opening paragraph** shrinks to what dune's domain-language rules ask (one or two sentences on what the context is); mount paths, crate lists and project names are already in ADR-0009 and `ARCH-MAP.md`; its two `Not yet in code:` lines go (an ADR form, duplicated in ADR-0009).
- **Test renames**: `view_reading_chunk_html_is_byte_identical_to_admin_render` (`server/tests/tei_serve_boot.rs`) and the `admin_html` / `admin_chunk0_html` locals in `server/tests/tei_serve_boot.rs`, `server/tests/renderer/dt_worked_example_end_to_end.rs`, `server/tests/renderer/viewer_handle_equivalence.rs`. A renamed test keeps its body; `just test` shows it still passes under the new name.
- **CSS class `.dt-inspect`**: comments that say it serves a caller's inspect overlay are restated as what DaTEI emits; the class stays.
- **Golden fixtures**: comments in `server/tests/golden_crawl.rs`, `server/tests/golden/datei.toml`, `server/tests/support/presenter.rs` and `support/render.rs` that say the goldens were recorded with "the incubator's presenter" state only what the fixtures pin.
- **Out of scope**: the provenance note on `shared/image-viewer` in `docs/src/repo_structure.md` (a shared crate, not DaTEI); CPE's incubator mentions (ADR-0007, ADR-0011, CPE's `ARCH-MAP.md` entries; DEV-8673); enforcing the split rule (DEV-8672); DaTEI's rules, its TEI references and the eng binding (a second change).
- **Commits**: one commit per scope per slice (`docs/src/git-conventions.md`); `just commit-lint` before pushing.

## Implementation Phases

#### Phase 1: DaTEI's vocabulary and decision records name no caller

- [x] `areas/access/datei/CONTEXT.md`: remove the **Configurator** glossary entry and every other caller mention (opening paragraph, **Configuration**, **File layout**, **Extracted, Edited and Applied CSS**, the example dialogue, the flagged ambiguity); restate each DaTEI fact in its own terms
- [x] `areas/access/datei/CONTEXT.md`: shorten the opening paragraph to what the context is, dropping mount paths, crate lists, project names and both `Not yet in code:` lines
- [x] `areas/access/datei/CONTEXT.md`: add the glossary entries **Preview** and **Writable handle** (the latter without the word "admin")
- [x] `areas/access/datei/CONTEXT.md`: in the Presenter's `_Avoid_` line, drop `da-tei` and replace "the admin" with "the writable handle"
- [x] `areas/access/CONTEXT.md`: drop the `_Avoid_` term "da-tei (the incubator's configurator binary)"
- [x] ADR-0009: rewrite in place to DaTEI's decision without the incubator or the Configurator
- [x] ADR-0009: state the "only the current configuration format" deviation in DaTEI's terms (the Rebuild reads only the current `ConfigDoc` format), without its passed end condition
- [x] `ARCH-MAP.md`, DaTEI entry: no change needed: it names no caller, and "The kit is at its seven-file budget" is the map's convention in every entry, not point-in-time state
- [x] `grep -niE 'configurator|incubator|da-tei' docs/adr/0009-*.md areas/access/CONTEXT.md areas/access/datei/CONTEXT.md` returns nothing
- [x] Run `just check`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 2: DaTEI's docs name no caller

- [x] `docs/src/datei/viewer.md`: restate or remove every caller mention and the GUI vocabulary ("Final Styles", "the style editor", "the Driving File tab's Column flow choice") as configuration
- [x] `docs/src/datei/milestones.md`: restate or remove every caller mention; state the non-nesting split rule as DaTEI's
- [x] `docs/src/datei/display-units.md`: restate its caller mention; state the non-nesting split rule beside the split description
- [x] `docs/src/datei/architecture.md`: restate or remove every caller mention
- [x] `docs/src/datei/operations.md`: restate the operator's update step without a tool (edit `datei.toml`, `file-layout.xml` and `file-mapping.json` against the DaTEI being deployed), without `da-tei backup` and the ticket reference
- [x] `docs/src/datei/search-index.md`: restate or remove every caller mention
- [x] `docs/src/datei/chunks-two-layer.md`: restate or remove every caller mention, keeping the "unverified" note's substance
- [x] `docs/src/datei/whitespace.md`: describe the content-model table as derived from TEI P5's `p5subset.xml` per release, and restate the other caller mention
- [x] `docs/src/datei/fields.md`, `realisation.md`, `toc.md`, `reproduction.md`, `registers.md`: restate or remove each caller mention
- [x] `grep -rniE 'configurator|incubator|da-tei' docs/src/datei` returns nothing
- [x] `grep -rniE 'final styles|style editor|driving file tab|\bGUI\b' docs/src/datei areas/access/datei` returns nothing
- [x] Run `just check`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 3: DaTEI's code comments and tests name no caller

- [x] Restate or remove every caller mention in comments under `areas/access/datei/core/` (including the module comment of `core/src/ir/content_model.rs`, describing the table as derived from TEI P5's `p5subset.xml` per release)
- [x] Restate or remove every caller mention in comments under `areas/access/datei/store/` and `areas/access/datei/store-build/`, "admin" becoming "writable handle"
- [x] Restate or remove every caller mention in comments under `areas/access/datei/web/`, `areas/access/datei/server/src/` and `server/tools/`
- [x] Rename the test `view_reading_chunk_html_is_byte_identical_to_admin_render` and the `admin_*` locals in `server/tests/` to "writable handle" names, and restate the caller mentions in the test comments there
- [x] Restate the golden-fixture comments (`server/tests/golden_crawl.rs`, `server/tests/golden/datei.toml`, `server/tests/support/`), comment lines only
- [x] `grep -rniE 'configurator|incubator|da-tei|\badmin' areas/access/datei` returns only `adminInfo`, a TEI element name, wherever it appears
- [x] `git diff -U0 origin/main -- '*.rs' | grep '^[+-]' | grep -vE '^(\+\+\+|---)|^[+-]\s*//'` lists only the renamed test identifiers and locals
- [x] Run `just check && just test`; it passes, with `golden_crawl` unchanged and no golden re-recorded
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

#### Phase 4: DaTEI's docs match the code

- [x] `docs/src/datei/chunks-two-layer.md` (done in Phase 2, where the caller mention had to be restated): state that the Rebuild repopulates Layer B for every view (`rebuild_project_derived_with`, `store-build/src/pipeline.rs`) and then restores the configured labels and order
- [x] `docs/src/datei/architecture.md`: add `/{project}/{view}/toc` (`panel_filter::results_handler`) to the route table
- [x] `docs/src/datei/architecture.md`: state that `check-datei-no-fs.sh` lets two files open a connection, `IrDb` and `ReadModel`'s pool
- [x] `docs/src/datei/milestones.md`: point the `Open`/`Close` synthesis reference to §6, not §4a
- [x] `docs/src/datei/viewer.md`: move the file-driven layout paragraph under the `file_driven` slot kind
- [x] `docs/src/datei/viewer.md`: replace the claim that `CLAUDE.md` forbids a hidden styling mechanism by the rule's real owner, or drop the attribution if no document states it
- [x] `ARCH-MAP.md`, DaTEI entry: add **Preview** and **Writable handle** to the design vocabulary listed under Key entities
- [x] Refresh the DaTEI fingerprint in `ARCH-MAP.md` with `dune:dune-map`, as the last edit of the branch under `areas/access/datei/`
- [x] Run `just check`; it passes
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

## Acceptance Criteria

- [x] No file under `docs/src/datei/`, `areas/access/datei/`, the DaTEI entry of `ARCH-MAP.md`, `areas/access/CONTEXT.md` or ADR-0009 names the Configurator, dsp-incubator, the incubator or `da-tei`, or uses GUI vocabulary for configuration
- [x] Every DaTEI fact a removed mention carried is still stated, in DaTEI's terms
- [x] `CONTEXT.md` defines **Preview** and **Writable handle**, and has no **Configurator** entry
- [x] ADR-0009 reads as DaTEI's current decision, rewritten in place, with the previous decision in its commit body
- [x] The wrong or outdated statements in Phase 4 are corrected and the ARCH-MAP fingerprint is current
- [x] `just check && just test` passes; no behaviour changes

## Human Actions

| Id | Action | Who | When | Why not the agent |
|----|--------|-----|------|-------------------|
| H1 | Name when ADR-0009's "only the current configuration format" deviation ends, if it should end; the rewrite leaves it open otherwise | domsteinbach | after ship | An architectural decision for DaTEI's owner |
| H2 | Merge this PR before the PR that adds DaTEI's rules and the eng binding, which edits `CONTEXT.md` after it | domsteinbach | after ship | Merging is the owner's decision |

## Dependencies & Risks

- **A restated fact turns out to be a caller's rule, not DaTEI's.** Each restatement is checked against the code before it is written; a rule DaTEI does not hold is removed, not restated (the split rule is DaTEI's, enforced later under DEV-8672).
- **ADR-0009 carries more than the caller passages.** The rewrite keeps every decision that still holds and its `Enforced by:` line; only the incubator's story goes.
- **Overlap with the second change** (DaTEI's rules, TEI references, eng binding): this plan adds no rules and no binding, so the two do not touch the same text except `CONTEXT.md`, where this plan lands first.

## Success Metrics

- The greps in Phase 2 and Phase 3 return nothing beyond the named exceptions.
- `just check && just test` passes on the branch as on `main`.

## References

- `docs/adr/CLAUDE.md`, ADR-0006 (decision records hold only the current decision)
- `docs/src/git-conventions.md` (commits, history in git)
- dune `domain-language.md` (CONTEXT.md shape), `map-format.md` (fingerprint)
- Code: `store-build/src/pipeline.rs` (`repopulate_layer_b`, `rebuild_project_derived_with`), `server/src/serve.rs` (route list), `.github/scripts/check-datei-no-fs.sh`, `core/src/ir/content_model.rs`, `store-build/src/ir/convert_config.rs`
