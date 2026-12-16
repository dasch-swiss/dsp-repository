---
plan: docs/specs/2026-12-16-textual-realisation/02-feat-textual-realisation-plan.md
target_repo: /Users/dominiquesteinbach/repos/dasch-swiss/dsp-repository/.claude/worktrees/datei-realisation
base_commit: 72775695a
branch: feature/dev-8503-da-tei-textual-realisation-one-module-for
started: 2026-12-16
problem: >
  DaTEI handles places with several forms (w/@norm, choice sic|corr, subst
  del|add, optional del) with four separate mechanisms; rendering and search
  decide separately which form counts, a toggle cannot change the text, and
  spacing around forms a view hides is decided once per view. One project
  declaration of realisations with levels selected per project, view and
  toggle, opt-in substitution, level-aware spacing and search indexing of
  every form replaces them.
status: complete
---

# Execution Journal: 02-feat-textual-realisation-plan

## Repos

| repo | base_commit | branch | merge_strategy | status | pr |
|------|-------------|--------|----------------|--------|----|
| dsp-repository | 72775695a | feature/dev-8503-da-tei-textual-realisation-one-module-for | rebase | shipped | https://github.com/dasch-swiss/dsp-repository/pull/726 |

## Phases

| phase | status | phase_base | review_fix_rounds |
|-------|--------|------------|-------------------|
| 1 | reviewed | dsp-repository@2fe2d9ed | 1 |
| 2 | reviewed | dsp-repository@75b5aa8d | 1 |
| 3 | reviewed | dsp-repository@6e816789 | 1 |
| 4 | reviewed | dsp-repository@f6c88ee5 | 1 |
| 5 | reviewed | dsp-repository@b4b9fb27 | 1 |
| 6 | reviewed | dsp-repository@36b99da8 | 1 |
| 7 | reviewed | dsp-repository@1683217b | 1 |

## Chunk queue

| id | repo | files | depends_on | checkboxes | acceptance | context | replaces |
|----|------|-------|------------|------------|------------|---------|----------|
| 1.1 | dsp-repository | core/src/config/realisation.rs, core/src/config/mod.rs | — | name newtypes; LevelSelector; realisation types via RawPlace; name refusal; place-kind refusal; tests for both | the types parse the plan's TOML shape and refuse bad names and places | core/src/config/mod.rs:257 § Toggle (serde style) | — |
| 1.2 | dsp-repository | core/src/processing/realisation.rs, core/src/processing/mod.rs | 1.1 | RealisationProblem/RealisationFinding; level derivation; place identity; matching; duplicate/unknown-level/mixed findings; kind-free references; TEI diplomatic default; @orig inversion; override; their tests | pure logic with table-driven tests per PRD row | core/src/processing/toggles.rs (validation style) | — |
| 1.3 | dsp-repository | store/src/ir/error.rs, store/src/ir/config_doc.rs, store-build/src/ir/config_doc.rs, store/src/ir/db.rs, store-build/src/ir/db.rs | 1.2 | IrError variants; ProjectDoc.realisation + export; project_meta key; wipe list; reader | declaration round-trips through apply and export | store/src/ir/config_doc.rs:146,443; store-build/src/ir/config_doc.rs:77-145 | — |
| 1.4 | dsp-repository | core/src/ir/view_config.rs, core/src/config/mod.rs, core/src/processing/toggles.rs, store-build/src/ir/view_config.rs, store/src/ir/view_config.rs, store/src/ir/config_doc.rs | 1.3 | view key Realisation (+ parser, set arm, reader); toggle `levels`; unknown toggle keys refused; binding/view refusals | bindings to unknown realisations/levels are refused naming view, toggle, binding | core/src/ir/view_config.rs:77,602,673,818,1271; store-build/src/ir/view_config.rs:20; store/src/ir/config_doc.rs:716,812 | — |
| 1.5 | dsp-repository | store/src/ir/config_doc.rs, store/src/ir/schema.rs, store-build/src/ir/convert_config.rs, tests/fixtures pinning versions | 1.4 | version bumps; fixture rewrite; format-14 refusal; converter stop | format 14 refused with the reconfiguration error; suite green at 15 | store/src/ir/config_doc.rs:63,100-123; store/src/ir/schema.rs:25; store-build/src/ir/convert_config.rs:773-835 | — |
| 1.6 | dsp-repository | store/src/ir/config_doc.rs, store-build/src/ir/config_doc.rs, store-build/src/rebuild.rs, store-build/tests/* | 1.5 | pure findings function; apply_config returns findings; RebuildReport; store-build tests (round trip, findings, unknown binding, toggle unknown key, format 14) | apply_config returns findings for a duplicate place | store-build/src/rebuild.rs:148,240; store-build/src/ir/config_doc.rs:36 | — |
| 2.1 | dsp-repository | web/src/viewer/render_chunk.rs, store/src/viewer/table_reads.rs, web/src/viewer/driven_printer.rs, server/src/serve*.rs | — | render context refactor (no behaviour change) | existing snapshots unchanged | render_chunk.rs:310,519,994; table_reads.rs:67,215 | — |
| 2.2 | dsp-repository | core/src/processing/realisation.rs, store/src/ir/config_doc.rs | — | precedence; all/off; active option; first-declared conflict; toggle overlap finding; resolved levels per view; their tests | selection rules unit-tested; report carries overlap and resolved levels | core/src/processing/realisation.rs; store/src/ir/config_doc.rs realisation_report | — |
| 2.3 | dsp-repository | web/src/viewer/carried_query.rs, web/src/viewer/toggle_controls.rs, web/src/presenter/mod.rs, server/src/serve/*.rs, server/tests/* | 2.1, 2.2 | SelectedLevels next to CarriedQuery::for_view; RealisationRender in the context; stamp; TOC panel stamp; server tests | each option's URL renders its level stamp; popover/search landing/TOC carry it | carried_query.rs:116,220; toggle_controls.rs:74; presenter/mod.rs:578,584; serve/panel_filter.rs:61; serve/unit_list.rs:44 | — |
| 3.1 | dsp-repository | core/src/processing/realisation.rs (or substitution module), core/src/processing/dom_generator_ir.rs if needed | — | substitution step; fallbacks; kept nested elements; form-text/realisation/level stamps; empty form; no text node; opt-in findings | pure tests per case | core/src/processing/text_from_attribute.rs:22; types.rs:671 RenderEvent | — |
| 3.2 | dsp-repository | web/src/viewer/render_chunk.rs, store/src/viewer/table_reads.rs, web/src/viewer/driven_printer.rs, store-build/src/viewer/nav_prepare.rs, server/tests/renderer/* | 3.1 | RealisationRender in context; thread painters; nav tables live + fingerprint; renderer tests | renderer tests for each case on text, table, file-driven | render_chunk.rs CellRenderCtx; table_reads.rs:67,302; nav_prepare.rs:81; dt_paint.rs:54 | — |
| 3.3 | dsp-repository | core/src/ir/view_config.rs, store(-build) view_config, config_doc, landing.rs, snippets.rs, convert_config.rs, tests | 3.2 | remove text.from_attribute key + refusal by name; landing/snippets on realisation reader; converter lift; tests | current doc with the key refused; format 14 with it converts; snippet/landing outputs unchanged | landing.rs:181,256; snippets.rs:360,509; convert_config.rs table | — |
| 4.1 | dsp-repository | core/src/processing/realisation.rs or a spacing module, core/src/processing/whitespace.rs, core/BUILD.bazel (proptest) | — | hidden set; gap merge; trailing gaps; whitespace scans honour set; rule space after hidden close; proptest | pure tests incl. X <app>…</app>, and del at none | whitespace.rs:186,192,352,365; render.rs:243,376 | — |
| 4.2 | dsp-repository | web/src/viewer/render_chunk.rs, store/src/viewer/table_reads.rs, server/tests/renderer/* | 4.1 | apply at finish_cell and node paint; DOM keeps forms; renderer tests | listed renderer tests pass | render_chunk.rs finish_cell; table_reads.rs node_paint | — |
| 5.1 | dsp-repository | store/src/ir/search_strings/walk.rs, core/src/ir/search_strings/*, store/src/ir/search_index/{fingerprint,mod}.rs, store-build/src/ir/search_index/build.rs, core/src/processing/realisation.rs (TEI default declaration) | — | walker from declaration; attributes loaded; fingerprint part + ENGINE_VERSION 9; routing by diplomatic set; one string per cross-sequence pair; same-sequence readings; @orig; optional supplied; built-in default declaration | index tests per case | walk.rs:58,560,564,652,686; chars.rs:83; fingerprint.rs:128,160; search_index/mod.rs:34 | — |
| 5.2 | dsp-repository | store/src/ir/schema.rs, store-build/src/ir/search_index/{build,mod}.rs, core/src/ir/search_query/mod.rs, store/src/ir/search_query/{matching,expand,snippets,sets}.rs | 5.1 | src_norm column, search_fts third column, norm_case second column, vocab/FST reuse, clear_content, normalised search over both | Zeyt and Zeit both found normalised; diplomatic only Zeyt | schema.rs:1142-1238; build.rs:173-232,293,451; matching.rs:345,437,505; expand.rs:331 | — |
| 5.3 | dsp-repository | core/src/ir/search_profile.rs, core/resources/search-profile-default.toml, store/src/ir/search_query/{sets,text,snippets}.rs, store-build/src/ir/convert_config.rs, store-build/src/rebuild.rs, core/tests/search_strings_no_element_names.rs, areas/deposit/vre-bridge/inputs/083C/datei.toml | 5.2 | remove normalized_from/variants/optional (refused by name); converter lift; labels/sets/text roles from declaration; inner_whitespace moves; no-element-names test; fingerprint encoding; cap into RebuildReport; port tests; convert Keller config | profile tests ported; labels unchanged; Keller config converts and applies | search_profile.rs:48,81,225,413; sets.rs:1028,1067; text.rs:45; snippets.rs:1126,1249; toml:65-78 | — |
| 5.4 | dsp-repository | store/src/ir/search_strings/walk.rs, store/src/ir/search_query/{matching,sets,snippets}.rs, store/src/ir/search_index/fingerprint.rs, store/src/ir/db.rs, core/src/{config,processing}/realisation.rs, core/resources/realisation-tei-default.toml, docs/src/datei/search-index.md, areas/deposit/vre-bridge/inputs/PROVENANCE | 5.3 | Phase 5 review fixes | break, ends_row, nested-pair tests | walk.rs, matching.rs | — |
| 6.1 | dsp-repository | store/src/ir/search_query/landing.rs, server/src/{search_service,serve}.rs, core/src/processing/substitution.rs | 5.4 | landing at the request's selected levels through the painters' rule; whole-element marks for hits in forms not displayed as text | replaced text, attribute form at `text`, element without text node, `sic` under `corr`, toggle reaches landing | landing.rs:182,260; search_service.rs:140; serve.rs:1073 | — |
| 6.2 | dsp-repository | store/src/ir/search_query/{snippets,sets}.rs | 6.1 | snippets render matched tokens from the matched sequence; context at the request's levels through the same rule; element children batched into the node query | `sic` hit shows `sic`; `@norm` hit shows the normalised form; page, marks and snippet agree under a toggle | snippets.rs:521; sets.rs read_child | — |
| 6.3 | dsp-repository | store/src/ir/search_query/{snippets,results}.rs, core/src/processing/realisation.rs, store/src/ir/search_strings/walk.rs, server/src/search_service.rs | 6.2 | snippet whole in the matched sequence (owner decision) | sequence context, @norm, both sequences, two hits, non-ASCII | snippets.rs write_window | — |
| 6.4 | dsp-repository | core/src/processing/{realisation,substitution,hidden_forms}.rs, store/src/ir/search_query/{landing,matching,snippets,sets}.rs, server/src/{search_service,serve}.rs, web/src/viewer/carried_query.rs | 6.3 | Phase 6 review fixes | parity, outermost host, fallback, dedupe, non-ASCII, kept exclusion | landing.rs text_nodes_of | — |
| 7.1 | dsp-repository | docs/src/datei/{realisation,viewer,whitespace,search-index}.md, docs/src/SUMMARY.md | 6.4 | user docs | docs build, links | — | — |

## Chunks

| id | repo | status | commit(s) | summary | blocker |
|----|------|--------|-----------|---------|---------|
| 1.1 | dsp-repository | complete | ffc01178 | realisation config types (names, places via RawPlace, level selector, search list) with refusals and round-trip tests | none |
| 1.2 | dsp-repository | complete | 77424a34 | pure realisation logic: validate, level derivation, place identity/matching, findings, TEI diplomatic default with @orig inversion and override | none |
| 1.3 | dsp-repository | complete | 69e54b0b | IrError variants; ProjectDoc.realisation stored as JSON (`realisations_json`), wiped, read, exported, validated | none |
| 1.4 | dsp-repository | complete | 23249602 | view key `view.realisation`, toggle option `levels` with deny_unknown_fields, binding/view refusals on set and apply | none |
| 1.5 | dsp-repository | complete (superseded by 1.7) | 4cf48d84 (rewritten as ed1702e6) | format 15 / schema 71; older formats refused with ReconfigureForRealisations; converter lifts nothing, rewrite pipeline removed, public signature kept | none |
| 1.6 | dsp-repository | complete | e4286817 | realisation_report over a ConfigDoc; apply_config returns ApplyReport; RebuildReport carries it | none |
| 1.7 | dsp-repository | complete | ed1702e6 (squashed into ed1702e6) | converter pipeline restored, formats 13/14 lift to 15; older formats given to apply refused with ConfigVersionMismatch | none |
| 1.8 | dsp-repository | complete | 91b20145, 4fa9b19c | review fixes (XML names, reserved words, diplomatic-list finding, Display, constants, test strength, converter table, Keller config to format 15) and ARCH-MAP/CONTEXT vocabulary | none |
| 2.1 | dsp-repository | complete | 9a4f0fea | CellRenderCtx bundles per-page render values; render_grid_cell_body 20→5 args, finish_cell 10→4; NodeReads unchanged | none |
| 2.2 | dsp-repository | complete | c05e3750 | select_levels (toggle > view > project > none, all, off, first-declared), active_option, toggle-overlap finding, resolved levels per view in RealisationReport | none |
| 2.3 | dsp-repository | complete | ee47da36 | SelectedLevels resolved in CarriedQuery::for_view; data-datei-level-* stamp beside the toggle stamp; TOC panel wrapper stamped in drawer and fragment | none |
| 2.4 | dsp-repository | complete | 508582a8 | review fixes: one active-option rule, select_levels takes held options, view_report in core, levels_without_toggles, stamp comment + debug_assert, non-vacuous tests, shared test fixtures | none |
| 2.5 | dsp-repository | complete | 6d910ce2 | checkbox-toggle level test; viewer.md describes the level stamp; ARCH-MAP level-selection entities (folded into 4fa9b19c) | none |
| 4.1 | dsp-repository | complete | 449443d6 | hidden_forms: not_displayed, merge_gaps (run rule), one absent set in all whitespace scans, no rule space after an absent close, proptest | none |
| 4.2 | dsp-repository | complete | 82e8a258 | RealisationRender::apply_displayed at finish_cell and node paint; renderer tests for spacing cases | none |
| 4.3 | dsp-repository | complete | 0ab779fd | merge_gaps reads text-internal side spaces (bare text `X <app>…</app>,` → `X,`), attaching-punctuation rule, independent cut-out reference in the property test | none |
| 4.4 | dsp-repository | complete | 661f16df | review fixes: apply_displayed the one entry; shared absent mask; ordinary spaces only (NBSP kept); neighbour-element edge gaps; adjacent hidden runs; no doubled gap at a parent edge; Unicode attaching punctuation without quotes; display contract doc; ARCH-MAP hidden_forms (folded into 4fa9b19c) | none |
| 5.1 | dsp-repository | complete | d2c0e18a | walker from stored or TEI default declaration; diplomatic-set routing; cross-sequence pairs one string; same-sequence readings; @orig; supplied normalised-only; realisations fingerprint part; ENGINE_VERSION 9 | none |
| 5.2 | dsp-repository | complete | d3b09ad2 | src_norm / src_norm_case columns in the FTS tables; normalised search over both sequences with per-sequence spans; occurrences deduped by covered text (two Phase 6 checkboxes landed early) | none |
| 5.3 | dsp-repository | complete | 1f01bf68 | normalized_from/variants/optional removed from the profile (refused by name); readers on the declaration via TextRules; converter lifts them; cap diagnostic test; Keller's shipped config is converter output and applies | none |
| 5.4 | dsp-repository | complete | 26bfb92e | review fixes: breaks carry their sequence; span columns in the segment query; empty ranges never deduped; one FTS5 column filter; node content computed once; TEI default as a resource parsed once; exhaustive fingerprint destructuring; search-index docs list the realisations part; Keller provenance names the converter; ARCH-MAP in 638e7821 | none |
| 6.1 | dsp-repository | complete | 017388bc | landing resolves the request's toggles via CarriedQuery and asks RealisationRender (host_of, names_place) what the page shows; hidden form, optional at none and attribute-form hits mark the place element per text node outside kept elements; replaced text keeps its range; a host without text is marked by its id | none |
| 6.2 | dsp-repository | complete | 5101d21b | snippets: matched tokens in the matched sequence, context through RealisationRender (scoped search resolves the view's toggles); attribute form follows the diplomatic set (TokenSequence) for snippets and landing; resolve_substituting_places removed; element children batched; five snippet expectations changed to show what matched | none |
| 6.3 | dsp-repository | complete | 5881ebea | owner decision: snippet whole in the matched sequence, only hits marked, no element text twice; one routing (form_target, optional_target, value_route in processing::realisation) shared by walker, TextRules::role and snippets; per-view renders and scoped_render removed | none |
| 6.4 | dsp-repository | complete | defb86d2 | review fixes: one `hiding` predicate and one replacement lookup shared by painters and landing (parity tests); outermost host by construction; id fallback for every host; dedupe by covered text ignoring whitespace; snippet marks the hit word of a verbatim value; landing reads a host's text once and ancestors once per request; `realisation_for`; `LandingQuery`/`LandingAt`; ARCH-MAP in be2f36e9 | none |
| 7.1 | dsp-repository | complete | 8503f26a | realisation.md + SUMMARY; viewer (substitution, live tables, realisations fingerprint part, toggle levels); whitespace (spacing around forms not displayed); search-index fixes; full gate green except the pre-existing `check-live-tests-ignored` script self-test under macOS bash 3.2; all datei test files registered; browser check on a toggle + substitution fixture passed | none |
| 7.2 | dsp-repository | complete | f2f62ebb | docs review fixes: hidden-content exception, live-table rule names `none`, left-gap rule, `off` state, Configurator prints the report, constants cited, architecture routing row | none |
| F.1 | dsp-repository | complete | 2de62b3b | final review fixes: live tables at any reachable form level (`reaches_a_form`, one owner); converter removes the found entry; distinct pair forms; toggle-only substitution not reported; forms decided once per parent (`ParentForms`); landing ranges shared, ticked and capped (`MAX_MARKED_RANGES`); TEI attributes in DaTEI's `data-datei-` namespace dropped; panel table `data-ignore`; levels documented as presentation, not redaction | none |
| F.2 | dsp-repository | complete | 27092222 | final simplifications: one `Sequence` beside `Target` (module cycle gone); `route_of` shared by text roles and walker; `Declaration::elements()` once; dead and one-caller API removed; long comments point to docs; ARCH-MAP route owner and main's mosaic fingerprint restored in f2b9f42b | none |
| 3.1 | dsp-repository | complete | bd54da27 | pure substitution step (kept milestones/notes/ptr/labels/images, fallbacks, empty form, textless element keyed to itself); RenderEvent::Open datei_attrs for DaTEI attributes; opt-in findings | none |
| 3.2 | dsp-repository | complete | 3f149fd4 | substitution on unit text, popovers, tables, file-driven grid; RealisationRender per request; substituting views' tables painted live; declaration in nav fingerprint; renderer tests | none |
| 3.3 | dsp-repository | complete | a3530092 | text.from_attribute removed (refused by name); snippets/landing on substituting places; converter lifts rules into `{element}-{attribute}` realisations + view substitute; footnote-number test | none |
| 3.4 | dsp-repository | complete | 7cf661d7 | review fixes: rules once per request; tables reuse the request's render; balanced-stream pass-through; kept subtrees substituted and search walks stop at them; narrowed live condition; attribute collision guard; converter name validation; more tests; ARCH-MAP substitution entry (folded into 4fa9b19c) | none |

## Deferrals

- Phase 6: a distinct highlight for hits in alternative forms or spellings (owner: nice to have, a follow-up beyond this plan).
- [settled] Browser verification (`eng:test-browser`): deferred to the final review (intake).
  settled: 2026-12-16, run in Phase 7 on a toggle + substitution fixture through access-server (built-in browser pane; agent-browser not installed)
- Phase 2: "pass `SelectedLevels` in the render context as `RealisationRender`" moved to Phase 3, where the painters first read it (an unread context field otherwise).
- [settled] Phase 5 review: batching `element_children` into the node query in `sets.rs` (`read_child`) and `snippets.rs` (`Tree::load`) moved to Phase 6.
  settled: 2026-12-16, batched in 6.2 (5101d21b), shared readers in 6.4 (defb86d2)

## Deviations

- Final review: `none` counts as a level that makes a view's prepared tables live (the reviewer proposed excluding it): `none` hides optional elements and changes spacing, so excluding it would leave the same mismatch. Decided by the executor (mechanics).

- Phase 6: owner decision (2026-12-16): a snippet is rendered whole in the token sequence that matched (PRD REQ-4.4 as written), not only its matched tokens with context at the view's levels as the plan's Phase 6 checkboxes said. Characters may repeat, elements not; only the hits are highlighted, each hit in a window marked. Snippets therefore read no view levels; the plan's "snippets … at the request's selected levels" and "page, landing marks and snippet agree on the substituted text" become: landing follows the request's levels, the snippet shows what matched. A distinct highlight for alternative forms is a follow-up.

- Phase 5: provisional: a project with no `[[realisation]]` gets a built-in TEI default declaration (choice sic|corr, abbr|expan, orig|reg; subst del|add; app lem|rdg; optional del, add, supplied, surplus) for search, mirroring the default search profile it replaces; with no level selected it changes no rendering. Decided by the executor under the owner's "TEI defaults are the way to go" (2026-12-16).

- Phase 4: from Phase 5 on, ARCH-MAP.md updates land as their own docs commits (folded at ship) instead of fixups into the Phase 1 commit, which rewrote every later hash at each phase.


- [settled] Phase 1: chunk 1.5 removed the converter's rewrite pipeline and refused older formats; the owner kept the converter API (2026-12-16) and then decided conversion stays the upgrade path.
  settled: 2026-12-16, pipeline restored and formats 13/14 lift to 15 in 1.7 (ed1702e6)

- Phase 1: owner decision (2026-12-16): `convert_config` stays the upgrade path while no edition is in production; older formats are converted, not refused. Reverses PRD US-5 "no migration" (PRD and plan updated); chunk 1.5's refusal and converter deletion are undone in 1.7. The conversion's details are decided by the executor without asking.

- Phase 1: `apply_config` returns `ApplyReport { dropped, realisations }` instead of `Vec<DroppedArtefact>`, as the plan specifies; dsp-incubator's CLI caller needs `.dropped` at its next vendor bump.

- Phase 3: snippets and landing marks read the substituting places at the levels without toggles, while painters honour the request's toggles; moved to Phase 6 as two checkboxes (one place rule, a cross-reader test). Docs for the live prepared tables and the fingerprint part moved to Phase 7.

## Side findings

- Final review: the TEI loader keeps no nesting-depth cap; spacing (`hidden_forms` `Scan::level`) and substitution recurse on element depth, so a pathologically deep document could exhaust the stack. Left for a follow-up (PR Leftovers).

- Final review: the rebase onto main replayed an ARCH-MAP commit that carried mosaic's old fingerprint; restored main's value in f2b9f42b.

- Phase 7: `just test`'s `test-scripts` fails 2 cases of `.github/scripts/check-live-tests-ignored.test.sh` locally: macOS bash 3.2 cannot parse a `case` inside `$(…)`; untouched by this branch, CI's bash is newer.

- Phase 7: a source-sequence snippet shows a space at an `<lb/>` inside a word (`Naturwissen- schaften`) where the page prints none; the behaviour predates this plan (an earlier snippet expectation already had it).

- Phase 6: a value written into an element without a source text node is dropped by the index (walk.rs `children`), so no search hit lands on it; the element-id mark is pinned by a render-level test only.

- [settled] Phase 6: an attribute form that `search.diplomatic` routes into the source sequence was not recognised by the landing.
  settled: 2026-12-16, `TokenSequence` in 6.2 (5101d21b)

- Phase 5 review: a pair with several forms in each sequence becomes two points (source-only and normalised-only), so `readings::enumerate` multiplies them (3×3 = 9 strings where 3+3 cover every distinct string) and reaches `READINGS_CAP` sooner. Kept: such pairs are rare (witness forms are all found, so `app` is one point) and the extra strings are redundant, not wrong.

- Phase 5: Keller's converted config declares nine realisations and no `apparatus` (its `app` rule was `join`); a document with only lifted `text.from_attribute` realisations no longer gets the TEI default, so the converter adds the default realisations when it lifts into a document without a profile.

- Phase 5: the source tokens' normalised forms are counted into `search_norm_vocab` (instead of reusing `search_vocab`) where the sequences differ, so expansion and the FST needed no change; a word in both sequences counts twice in `freq`.

- Phase 5: once a project stores any realisation, the TEI default declaration no longer applies; elements it does not declare fall back to profile rules until those kinds are removed (5.3), after which they are plain text. Default `choice` pairs are now one search string, not readings; seven existing tests declare both forms diplomatic to keep readings.

- [settled] Phase 4: load keeps a space that trails text before an element inside the text node (`X <app>` gives `Text("X ")`, no `Space` event), so `merge_gaps` alone leaves `X ,` in bare text; handled in chunk 4.3.
  settled: 0ab779fd

- [settled] Phase 3: the renderer note test asserts the note survives a substitution but not its footnote number (no reference rows set up); the numbered case is added in chunk 3.3.
  settled: numbered-note test in 3.3

- [settled] Phase 1: `XmlName` reused the permissive `ir::search_profile::valid_name`.
  settled: 2026-12-16, own XML-name check in the config module (91b20145)
- Phase 1: Keller's shipped config `areas/deposit/vre-bridge/inputs/083C/datei.toml` is a project configuration and must stay current; converted to format 15 (91b20145), its replaced rules are lifted in Phase 5.
- Phase 1: the view key is named `view.realisation` (dotted like `view.toggles`), not `realisation` as the plan's config sketch shows.
- Phase 1: diplomatic levels are per level name within a realisation; a realisation mixing `w/@orig` and `w/@norm` would find `text` through the `@norm` place. Such a realisation also raises the mixed-level-sets finding.

## Closeout

- root_cause: DaTEI decided which form of a place counts in four separate mechanisms — `text.from_attribute` per view, search profile `variants`/`optional`/`normalized_from` rules, spacing per view, and CSS alone for display — so rendering, spacing and search each answered "which form" on their own, and a toggle could only restyle, never change the text or what spacing and landing treat as shown.
- investigation: level names had to be derived mechanically (text, attribute names, form names, none) rather than chosen; a synoptic-style mode flag was avoided in favour of one declaration read by every surface. Search needed a second token sequence (`src_norm`) instead of readings for cross-sequence pairs. The snippet rule turned out to be an owner decision: the plan's "matched tokens only, context at the view's levels" repeated text, and the owner chose PRD REQ-4.4 as written (whole snippet in the matched sequence, only hits marked). Final review found prepared tables keyed on substitution instead of reachable levels, and per-child quadratic form checks.
- solution: one project `[[realisation]]` declaration (value, pair and optional places, `level`, `search.diplomatic`) with a built-in TEI default; level selection by toggle > view > project with a `data-datei-level-*` stamp; opt-in substitution of value places that keeps milestones, notes, pointers and labels; spacing that treats forms a level does not display as absent; search strings routed per sequence by the diplomatic levels, with normalised search over both sequences and dedupe by covered text; snippets in the matched sequence; landing marks at the request's toggle levels marking the place element for hits the page does not show as text. Hiding, replacement, sequence routing and place routes each have one owner in core. Config format 15 / schema 71 / search engine 9, with `convert_config` lifting formats 13–14.
- prevention: proptest for hidden-form filtering; parity tests between painters and landing for hiding and replacement; cross-sequence, non-ASCII, truncated-stream and malformed-declaration tests; a shipped-config test that fails when Keller's `datei.toml` falls behind the format; ARCH-MAP names each rule's single owner. Anti-patterns: a second reader of the declaration, a level rule re-derived outside `processing::realisation`, a snippet or landing path that reads view levels its own way.
