---
title: "feat: textual realisation in DaTEI"
type: feat
date: 2026-12-16
author: "Dominique Steinbach"
status: implemented
repositories:
  - name: dsp-repository
    path: /Users/dominiquesteinbach/repos/dasch-swiss/dsp-repository
prd: 01-textual-realisation-PRD.md
linear: DEV-8503
---

# feat: textual realisation in DaTEI

## Overview

Implement the PRD's realisation module in DaTEI (`areas/access/datei`): one
project declaration of realisations (places with several forms), a level per
realisation selected by toggle option, view or project, a level stamp on the
edition wrapper, spacing that follows the selected level, opt-in substitution
that replaces `text.from_attribute`, and a search index whose variant points and
token sequences come from the declaration instead of the search profile's
`variants` / `optional` / `normalized_from`. One PR in dsp-repository, phases as
commits.

## Problem Statement / Motivation

See the PRD. In short: a toggle cannot change the text, spacing around forms a
view hides is decided once per view, and search and rendering configure the same
forms twice in different vocabularies.

## Proposed Solution

A `realisation` module in `datei-core` owns the declaration, level derivation,
level selection, form resolution, substitution and the "not displayed" set. The
store persists the declaration as a project section and the view and toggle
settings as view config. The server resolves the selected levels once per
request, next to the toggle states, and threads them through every painter
(unit text, table cells, popover slots, file-driven cells) and the landing
marks. The search walker reads the declaration for its points and for which
token sequence each form enters; the index gains a normalised column for the
source sequence so normalised search can match both sequences.

### Config shape (settled here, per the PRD's open question)

```toml
# datei.toml — project section, an array of tables
[[realisation]]
name = "spelling"
places = [ { element = "w", attribute = "norm" }, { element = "pc", attribute = "norm" } ]

[[realisation]]
name = "corrections"
places = [ { element = "choice", forms = ["sic", "corr"] } ]
level = "corr"                                   # optional, project scope

[[realisation]]
name = "abbreviations"
places = [ { element = "choice", forms = ["abbr", "expan"] } ]
search = { diplomatic = ["abbr", "expan"] }      # optional, replaces the TEI default

[[realisation]]
name = "deletions"
places = [ { element = "del", optional = true } ]
```

View key `realisation` (JSON at leaf, like `view.toggles`):

```json
{ "corrections": { "level": "all" },
  "spelling":    { "level": "norm", "substitute": true } }
```

Toggle option bindings: an optional `levels` map on a toggle option.

```json
{ "name": "ansicht", "label": "Ansicht", "default": "dipl",
  "options": [ { "name": "dipl", "label": "diplomatisch" },
               { "name": "norm", "label": "normalisiert",
                 "levels": { "spelling": "norm", "revisions": "add" } } ] }
```

Core types (sketch, `core/src/config/mod.rs`, serde like `Toggle`; fields stay
private where invariants hold, constructors validate):

```rust
pub struct RealisationName(String);   // TryFrom<String>: [a-z0-9-]; serde(try_from/into = "String")
pub struct LevelName(String);         // a derived level name; never "all"
pub struct XmlName(String);           // element, attribute and form names
pub enum LevelSelector { All, Named(LevelName) }   // config only: "all" parses to All

pub struct Realisation {
    name: RealisationName,
    places: Vec<Place>,
    level: Option<LevelSelector>,     // project scope
    search: Option<RealisationSearch>,
}
#[serde(try_from = "RawPlace", into = "RawPlace")]  // RawPlace: element + Option attribute/forms/optional,
pub struct Place { element: XmlName, kind: PlaceKind }  // deny_unknown_fields; try_from counts the kinds
pub enum PlaceKind { Value { attribute: XmlName }, Pair { forms: Vec<XmlName> /* ≥ 2 */ }, Optional }
pub struct RealisationSearch { diplomatic: Vec<LevelName> }
pub struct SelectedLevels(BTreeMap<RealisationName, LevelName>);  // deterministic stamp order
```

Every new config struct uses `deny_unknown_fields`. Refusals are a core
`RealisationProblem` enum surfaced as one `IrError::RealisationInvalid(Vec<RealisationProblem>)`
(precedent: `SearchProfileInvalid`); an older format is refused with
`ConfigVersionMismatch` and converted with `convert_config`; a replaced key in
a current document is refused by name (unknown key); non-blocking findings are
a `RealisationFinding` enum, never strings.

## Alternative Approaches Considered

- **Store a rendering per level.** Rejected in the PRD (approach A): levels
  resolve per request.
- **Normalised search over the `norm` column only, keeping witness text in the
  normalised sequence.** Cheaper (no new column), but a pair place puts one
  form per sequence in one search string (REQ-4.15): the normalised sequence
  holds `corr`, not `sic`, so "Zeyt" would not be found by normalised search.
  A normalised column for the source sequence (`src_norm`) is the smallest
  index change that meets REQ-4.14.
- **Refuse older configs instead of converting.** Rejected by the owner:
  `convert_config` stays the upgrade path while no edition is in production.

## Technical Considerations

- **Config storage.** `ProjectDoc` (`store/src/ir/config_doc.rs:146`) gains
  `realisation: Vec<RealisationDoc>` (pattern: `registers`, `:162`). It is
  stored canonically in `project_meta` under a new key, added to
  `wipe_config_and_derived`'s key list (`store-build/src/ir/config_doc.rs:93`),
  written in `apply_project_meta` (`:104`) and exported (`store/src/ir/config_doc.rs:443`).
- **Crate placement** (ADR-0009 edges): the realisation module is pure code in
  `datei-core` (no database, no filesystem); declaration reads are `datei-store`
  functions; writes stay in `datei-store-build`; new search-index writes stay under
  `store-build/src/ir/search_index` (`core/tests/search_index_sole_writer.rs`).
  Bazel visibility, `check-capability-deps.sh` and `check-datei-no-fs.sh` enforce
  it; new files are added to their crate's `BUILD.bazel`, never tagged `manual`.
- **Cross-checks** (toggle bindings, view settings against the declaration) go
  into `validate_definitions` (`store/src/ir/config_doc.rs:716`), which restore
  also runs before its file swap, and into `view_config::set`
  (`store-build/src/ir/view_config.rs:20`).
- **Findings.** `RebuildReport` (`store-build/src/rebuild.rs:148`) is produced
  only by a rebuild; `apply-config` and restore run in the dsp-incubator CLI and
  call `apply_config` and `validate_definitions` directly. So the non-blocking
  findings (REQ-1.5, 1.8, 1.13, 2.12, 2.13, 2.14, 3.7, 4.12) come from one pure
  function over a `ConfigDoc` beside `validate_definitions`, which `apply_config`
  also returns (its return type is extended beside `Vec<DroppedArtefact>`) and
  `RebuildReport` carries. `view_config::set` returns `Result<(), IrError>`: it
  refuses, and its findings surface on the next apply. Printing is the CLI's job
  in dsp-incubator (see Dependencies). Refusals (REQ-1.12, 3.6, 5.1) are
  `IrError` values that stop apply.
- **Versions.** `CONFIG_FORMAT_VERSION` 14 → 15 (`store/src/ir/config_doc.rs:63`),
  `SCHEMA_VERSION` 70 → 71 (`store/src/ir/schema.rs:25`), search
  `ENGINE_VERSION` 8 → 9 (`store/src/ir/search_index/mod.rs:34`). The fingerprint
  gains a `realisations` part (`store/src/ir/search_index/fingerprint.rs`); its
  destructuring guard and `core/tests/search_index_fingerprint_keys.rs` enforce it.
- **Level selection per request.** Computed next to `CarriedQuery::for_view`
  (`web/src/viewer/carried_query.rs:220`; toggle resolution at `:116`), not only
  in `server/src/serve.rs:796`, because the unit list (`server/src/serve/unit_list.rs:44`), the
  preview fragment (`render_chunk.rs:145`, also used by `serve/reproduction.rs`)
  and the TOC panel (`serve/panel_filter.rs:61`) build their own `CarriedQuery`.
  The result travels in one `RealisationRender` context (declaration, selected
  levels, the view's substitution settings, the not-displayed set), introduced by
  a refactor that first gathers the per-request values `render_grid_cell_body`
  takes today (about 20 arguments), so no painter gains loose parameters. The
  stamp is written beside the toggle stamp (`web/src/viewer/toggle_controls.rs:74`,
  called from `web/src/presenter/mod.rs:578`), which wraps unit text, tables and
  popover slots and the search landing (`serve.rs:1065`); the TOC panel table
  sits outside it (`presenter/mod.rs:584`) and gets its own stamp. The project
  landing page has no unit text.
- **Prepared navigation tables.** `store-build/src/viewer/nav_prepare.rs` paints
  published tables once at build time into `nav_prepared_*`, which presenter
  pages read (`store/src/viewer/entity_links.rs:59`); only tables for which
  `depends_on_request` (`core/src/viewer/dt_paint.rs:54`) holds go live. A table
  whose cells hold realisation places must go live, and the declaration enters
  that cache's fingerprint.
- **Not affected:** chunk labels, sort keys, field values and link text read the
  stored text as today (`store/src/ir/chunk_label_persist.rs:596`,
  `store/src/ir/fields_index/extract.rs:250`, `store/src/ir/query.rs:2598`) and
  ignore levels and substitution.
- **Substitution** replaces `core/src/processing/text_from_attribute.rs`. Today
  `take_content` drops every nested event; the new step keeps milestones
  (`lb`, `pb`, `cb`, `milestone`, `gb`, `anchor`), `note`, `ptr` and
  `LabelInsert` events and places them after the substituted text. An element
  without a text node gets a synthetic text event keyed to the element.
- **Spacing.** The set of forms not displayed (with their subtrees) replaces
  `emptied`. Load-time gap `Space` events are baked into the stream before any
  view rule (`ws_before` at `store/src/viewer/render.rs:376`, `ws_trailing` at
  `:243`), and the gap before `X <app>` belongs to `app`, not to the hidden
  `rdg`: the filter merges the `Space` events around any run that prints nothing
  at the selected level (an empty `lem` plus a hidden `rdg` included), drops the
  trailing ones inside hidden subtrees, and keeps the forms in the stream. It is
  a pure function in `core/processing`, applied at the two request-time sites
  between substitution and the whitespace rules (`web/src/viewer/render_chunk.rs:1031`,
  `store/src/viewer/table_reads.rs:302`). Inside `apply_whitespace_rules`, the
  functions `own_text` (`whitespace.rs:186`) and `next_sibling` (`:192`) and the
  local `next_is_space` / `last_is_space` scans (`:352`, `:365`) all honour the
  set, and a rule-inserted space after a hidden element's close is suppressed.
- **Search.** The walker (`store/src/ir/search_strings/walk.rs:58`) takes the
  declaration: pair places whose forms enter different sequences become one
  string with `Target::SourceOnly` / `Target::NormalizedOnly` pieces
  (`core/src/ir/search_strings/chars.rs:83`, `NormalizedOnly` exists but is
  unused); forms entering the same sequence stay readings (`visit_variants`
  `:686`, `optional` `:564`). Value forms use today's `Piece::Value` path; an
  `@orig` place inverts it. The source sequence's normalised forms already exist
  per token (`search_vocab.norm`, `store-build/src/ir/search_index/build.rs:451`):
  the index gains a `src_norm` column in `search_segments` (empty where the two
  sequences agree), a third column of the external-content `search_fts`
  (`store/src/ir/schema.rs:1168`) and a second column of the contentless
  `search_norm_case_fts` (`:1191`); expansion and the FST reuse `search_vocab`;
  `clear_content` resets the new columns. The cost is on the query side: `Form`
  (`core/src/ir/search_query/mod.rs:39`), `Positions` (`matching.rs:345`) and
  `load_rows` assume one column per form, and each match keeps its own spans.
  `core/tests/search_strings_no_element_names.rs:40` asserts `choice` from the
  default profile: it must collect names from the TEI realisation default too,
  which therefore lives outside `src/ir/search_strings/`.
- **Readers that use profile kinds.** Result-set labels and dimension values
  (`store/src/ir/search_query/sets.rs:1028`, `:1067`), `search_query/text.rs:45`
  and the snippet gap logic (`snippets.rs:1126`, `:1249`) read `variants` /
  `optional`. The replacement preserves today's output: text directly under a
  pair place's element is skipped; the first form in **document order** is the
  label's reading; `am` stays omitted; an optional element's content is read; the
  `inner_whitespace = "formatting"` that `choice` / `subst` / `app` carry today
  (`core/resources/search-profile-default.toml:67`, `:73`, `:78`) moves with them.
  For a pair across sequences the snippet gap logic excludes the other sequence's
  form (`sic` for a normalised match, `corr` for a source match).
- **Landing.** `landing_marks` runs at `server/src/search_service.rs:140`, before
  the unit read resolves toggles, and reads `resolve_text_from_attribute`
  (`landing.rs:181`) through SQL that assumes one rule per element (`:256`).
  `SelectedLevels` is computed before that call, and the lookup takes the places
  at the selected levels. `MarkRange` addresses text nodes (`landing.rs:26`): a
  whole-element mark is one range per contained text node, and text written into
  an element without a text node reuses the element's id.
- **Comments** follow `CONVENTIONS.md` `## Comments` (no REQ ids, plan phases or
  history). Tests are named `test_{what}_{condition}_{expected}`; rendered HTML is
  asserted with `insta` snapshots (accepted with `cargo insta accept`), tables of
  cases are table-driven, and tests needing a fixture fail rather than return early.
- **HTML escaping.** Attribute values (`data-datei-form-text`, level values) go
  through Maud's escaping, never `PreEscaped`; the dynamic attribute name
  `data-datei-level-{name}` is safe because `RealisationName` admits only
  `[a-z0-9-]` (which also keeps Datastar from reading a `__` modifier).
- **No change to controls.** The plan adds attributes and changes text; it adds or
  changes no control or interactive view, so no accessibility decisions are due.
- **Empty declaration.** A project without realisations takes an early return, so
  its HTML is byte-identical to today's.

## Implementation Phases

#### Phase 1: Declaration and config

### dsp-repository
- [x] Add the name newtypes `RealisationName`, `LevelName` and `XmlName` with validating `TryFrom<String>`
- [x] Add `LevelSelector` (`all` or a level name) for config values
- [x] Add the realisation types (`Realisation`, `Place` read through `RawPlace`, `PlaceKind`, `RealisationSearch`) to `datei-core` config with `deny_unknown_fields`, serde-compatible with the TOML shape above
- [x] Add the `RealisationProblem` refusal enum
- [x] Add `IrError::RealisationInvalid`
- [x] Add the `RealisationFinding` enum for non-blocking findings
- [x] Add `IrError::ReconfigureForRealisations { found_key }` (removed again in the Phase 1 review: older formats are converted, and a replaced key is refused by name)
- [x] Refuse a realisation name that is not unique or uses characters other than `a-z`, `0-9`, `-`
- [x] Refuse a place without exactly one of `attribute`, `forms` (two or more names) or `optional`, and names that are not XML names
- [x] Derive levels per place kind (`text` + attribute name; the form names; element name + `none`) and per realisation (the union of its places)
- [x] Define place identity: element + attribute (value), element + the set of form names (pair), element alone (optional)
- [x] Match an element to its places: a pair place on the same element is chosen by its form names; an element's children go to a pair place before an optional place
- [x] Keep the first of two identical places and return a finding
- [x] Return a finding for a project `level` the realisation does not have, and ignore it
- [x] Return a finding for a realisation whose places give different level sets
- [x] Reference realisations from views, toggles and search only by name and level, never by place kind, so a further kind leaves those shapes unchanged
- [x] Add the TEI default for the levels diplomatic search finds (witness forms yes; `corr`, `reg`, `expan`, `ex`, `supplied`, `me:norm` and attribute forms no)
- [x] Add the `@orig` inversion to that default (the attribute yes, the element's `text` no)
- [x] Let `search.diplomatic` replace the default for its realisation
- [x] Add `ProjectDoc.realisation` and its export
- [x] Store the declaration under a new `project_meta` key, written in `apply_project_meta`
- [x] Add that key to `wipe_config_and_derived`'s key list
- [x] Add the `store` reader for the declaration
- [x] Add the `ViewConfigKey::ViewRealisation` variant (`view.realisation`) with `to_dotted`, `parse` and the JSON leaf list
- [x] Add the syntax parser for the view `realisation` value (`level` incl. `all`, `substitute`)
- [x] Add the `view_config::set` arm and the `resolve_*` reader for the view key
- [x] Add the optional `levels` map to toggle options, accepting `all`
- [x] Refuse unknown keys in a toggle option, so a misspelled `levels` is not ignored
- [x] Refuse, in `validate_definitions` and `view_config::set`, a toggle binding or view setting that names an unknown realisation or level, naming view, toggle and binding
- [x] Bump `CONFIG_FORMAT_VERSION` to 15 and `SCHEMA_VERSION` to 71
- [x] Rewrite the test and fixture configs that pin format 14 to format 15, keeping their current keys
- [x] Refuse a format 14 document with `IrError::ReconfigureForRealisations` (superseded by the owner's decision: older formats are converted)
- [x] Restore `convert_config`'s pipeline and lift format 14 to 15 (version stamp; replaced keys are lifted when they are removed); older documents given to `apply_config` are refused with `ConfigVersionMismatch`
- [x] Stop `convert_config` lifting into format 15, with the same reconfiguration text in its refusal (superseded, see the converter checkbox above)
- [x] Add a pure findings function over a `ConfigDoc`, beside `validate_definitions`, returning the realisation findings and the resolved diplomatic levels per realisation
- [x] Return those findings from `apply_config` beside `Vec<DroppedArtefact>`
- [x] Carry them in `RebuildReport`
- [x] Test: a duplicate or badly formed name is refused
- [x] Test: a place with two kinds, or `forms` with one name, is refused
- [x] Test: level derivation per kind, and the union for a realisation with several places
- [x] Test: two pair places on `choice` (`sic|corr`, `abbr|expan`) each match their own elements
- [x] Test: a `del` inside `subst` goes to the pair place, a standalone `del` to the optional place
- [x] Test: a duplicate place yields a finding and the first declaration applies
- [x] Test: an unknown project `level` yields a finding and is ignored
- [x] Test: places with different level sets yield a finding
- [x] Test: every row of the PRD's diplomatic default table, including `@orig`
- [x] Test: `search.diplomatic` replaces the default for its realisation only
- [x] Test: a config with a realisation section round-trips through apply and export
- [x] Test: `apply_config` returns the findings of a config with a duplicate place
- [x] Test: a toggle option with an unknown key is refused
- [x] Test: an unknown toggle binding is refused with view, toggle and binding named
- [x] Test: a format 14 document is refused with the reconfiguration message (superseded)
- [x] Test: a format 13 and a format 14 document convert to 15 / 71 and apply
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

Phase 1 outcome: declaration, persistence, view key, toggle `levels`, format 15 with converter lift and the findings report landed; the review fixed name checks, reserved words, the diplomatic list check, test strength and kept Keller's shipped config current. Deferred to Phase X: none.

#### Phase 2: Level selection and stamp

### dsp-repository
- [x] Gather the per-request values `render_grid_cell_body` and `NodeReads` take into one render context, with no behaviour change (own commit; existing snapshots unchanged)
- [x] Add level selection by precedence: active toggle option, view setting, project `level`, none
- [x] Select no level for `all`, and nothing from a toggle at `off`
- [x] Treat a toggle option as active when the URL selects it, or else when it is the toggle's default, unless `off`; an unknown URL option falls back to the default
- [x] Resolve conflicting active options for one realisation in favour of the toggle declared first
- [x] Return a finding for two toggles of one view binding the same realisation
- [x] Return the resolved level per view and realisation in `RebuildReport`
- [x] Compute `SelectedLevels` next to `CarriedQuery::for_view`, so the unit page, unit list, preview fragment and TOC panel all get it
- [x] Stamp `data-datei-level-{name}="{level}"` for each selected level beside the toggle stamp
- [x] Stamp the TOC panel table, which renders outside the edition wrapper and alone at `/{view}/toc`
- [x] Test: precedence across toggle, view and project
- [x] Test: `all` from a view and from a toggle option selects no level
- [x] Test: a toggle at `off` falls back to the view or project level
- [x] Test: an unknown URL option falls back to the toggle's default
- [x] Test: two active options binding one realisation apply the first-declared toggle
- [x] Test: the resolved levels per view appear in `RebuildReport`
- [x] Test: each toggle option's URL renders its own level stamp
- [x] Test: a popover slot and the search landing render inside the stamped element
- [x] Test: the TOC panel carries the level stamp, also when served alone
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

Phase 2 outcome: level selection (toggle > view > project > none, `all`, `off`, first-declared), the render context, the per-request `SelectedLevels` and the `data-datei-level-*` stamp on the edition and TOC wrappers landed; the review unified the active-option rule, renamed the report's field to `levels_without_toggles`, strengthened tests and documented the stamp. Deferred to Phase 3: adding `RealisationRender` to the render context.

#### Phase 3: Substitution on every painter

### dsp-repository
- [x] Replace `text_from_attribute::apply` with the realisation substitution step for value places where the view opts in
- [x] Treat an element that lacks the declared attribute as having only the `text` level
- [x] Treat an element that lacks the selected level's form as having no level
- [x] Keep nested milestones, `note`, `ptr` and label inserts
- [x] Place the kept elements after the substituted text, in source order
- [x] Keep the replaced text as `data-datei-form-text` through a writer that takes any level name
- [x] Stamp `data-datei-realisation` and `data-datei-level` on a substituted element
- [x] Emit the element unchanged when the selected level is `text`
- [x] Emit the element without content when the selected form is empty
- [x] Write the selected form into an element without a text node, keyed to the element
- [x] Return a finding for a substitution opt-in on an element realisation, and ignore it
- [x] Return a finding for a substitution opt-in where no level is selected
- [x] Add `RealisationRender` (declaration, selected levels, the view's substitution settings) to the render context, built from the carried query's `SelectedLevels`
- [x] Thread `SelectedLevels` and the substitution settings through `render_grid_cell_body` and `finish_cell` (unit text, popover slots)
- [x] Thread them through `NodeReads` for table cells and the file-driven grid
- [x] Send a prepared navigation table whose cells hold realisation places to the live path (`depends_on_request`)
- [x] Add the declaration to the prepared navigation fingerprint
- [x] Remove the `text.from_attribute` view key; a current document carrying it is refused by name
- [x] Lift `text.from_attribute` in `convert_config`'s 14 → 15 step into a value realisation (named after element and attribute) plus the view's `level` and substitution opt-in, listing what it created
- [x] Move the landing lookup of substituted text off the one-rule-per-element SQL onto the places at the selected levels
- [x] Move snippet and landing code off `resolve_text_from_attribute` onto the realisation reader; `search_query_snippets.rs`, `search_landing.rs` and `landing_marks_normalised.rs` keep their expected output with their fixtures moved to realisations
- [x] Port `server/tests/renderer/text_from_attribute_render.rs` to realisations for the text slot, the table slot and the file-driven view
- [x] Test: a `w` without `@norm` at level `norm` renders as today
- [x] Test: a note inside a substituted word survives, with its number
- [x] Test: a `pb` inside a substituted word survives
- [x] Test: a label insert on a substituted element survives
- [x] Test: `norm=""` empties the element
- [x] Test: an empty `w` with `@norm` gets the form
- [x] Test: level `text` with substitution leaves the element unchanged
- [x] Test: a `@norm` value with `"><script>` is escaped in the text and in `data-datei-form-text`
- [x] Test: leading, trailing and inner whitespace of a replaced text survives in `data-datei-form-text`
- [x] Test: a prepared navigation table with a substituted cell follows the toggle's level
- [x] Test: an element-realisation opt-in yields a finding and changes nothing
- [x] Test: an opt-in without a selected level yields a finding
- [x] Test: a current document with `text.from_attribute` is refused naming the key, and a format 14 one with it converts
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

Phase 3 outcome: substitution replaces `text.from_attribute` on every painter (kept milestones, notes, pointers and labels; DaTEI's own attributes in `datei_attrs`), substituting views' tables go live when a non-`text` level is reachable, and the converter lifts `text.from_attribute`. Deferred to Phase 6: snippets and landing at the request's selected levels with one place rule and a cross-reader test. Deferred to Phase 7: docs for live prepared tables and the fingerprint part.

#### Phase 4: Spacing follows the selected level

### dsp-repository
- [x] Compute the set of forms the selected level does not display, with their subtrees, across nested realisations
- [x] Merge the load-time gap `Space` events around any run that prints nothing at the selected level, as if it were absent
- [x] Drop the trailing gap `Space` events inside hidden subtrees
- [x] Make `own_text`, `next_sibling` and the `next_is_space` / `last_is_space` scans inside `apply_whitespace_rules` honour the set, replacing `emptied`
- [x] Suppress a rule-inserted space after the close of a hidden element
- [x] Apply the filter as one pure function in `core/processing` at `finish_cell` and `table_reads` node paint, between substitution and the whitespace rules
- [x] Leave element forms and optional elements in the DOM at every level
- [x] Test: `<w>X</w> <app><lem/><rdg>Y</rdg></app><pc>,</pc>` reads `X,` at a level that does not display `rdg`
- [x] Test: `X <app><lem/><rdg>Y</rdg></app>,` reads `X,` at a level that does not display `rdg`
- [x] Test: the same unit reads `X Y,` with no level selected
- [x] Test: `X <del>doch</del> Y` reads with one space at `none` and as today at `del`, for one stored unit
- [x] Test: a toggle switching `sic`/`corr` spaces correctly in both states
- [x] Test: a realisation nested in a form not displayed takes no part in spacing
- [x] Test: a hyphenated continuation with `norm=""` keeps its spacing
- [x] Test: a `tei-del` at `none` is still in the HTML
- [x] Test: a table cell and a popover slot follow the same spacing as unit text
- [x] Property test (`proptest`): for generated event streams, filtering a form not displayed gives the same text as a stream without that form
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

Phase 4 outcome: spacing treats forms the selected levels do not display as absent (gap events and spaces inside text nodes, nested runs, parent edges, adjacent runs, no-break spaces kept, Unicode punctuation without quotes); every painter goes through `apply_displayed`; forms stay in the DOM. Deferred to Phase 7: the spacing documentation in `whitespace.md`.

#### Phase 5: Search index from the declaration

### dsp-repository
- [x] Pass the declaration to the walker and load the attributes its value places name
- [x] Add the `realisations` fingerprint part and bump `ENGINE_VERSION` to 9
- [x] Route each form by the diplomatic level set (default or override): found by diplomatic search → source sequence; otherwise → normalised sequence only
- [x] Build one search string per pair place whose forms enter different sequences
- [x] Keep separate readings only for forms of one place that enter the same sequence (`subst/del|add`, `app/lem|rdg`, optional elements)
- [x] Add a `src_norm` column to `search_segments`, empty where the two sequences agree
- [x] Add `src_norm` as a third column of `search_fts` and a case-kept column to `search_norm_case_fts`
- [x] Reuse `search_vocab` for expansion and the FST over `src_norm`
- [x] Reset the new columns in `clear_content`
- [x] Match normalised search against both the normalised column and the source sequence's normalised column
- [x] Move result-set labels, dimension values and `search_query::text` roles to the declaration: text under a pair element skipped, first form in document order, `am` omitted, optional content read
- [x] Move the `inner_whitespace = "formatting"` of `choice`, `subst` and `app` with their rules
- [x] Update `core/tests/search_strings_no_element_names.rs` to collect names from the TEI realisation default, which lives outside `src/ir/search_strings/`
- [x] Remove `Variants` and `Optional` from the fingerprint encoding
- [x] Remove `normalized_from` from the search profile; a current document carrying it is refused by name
- [x] Lift `normalized_from`, `variants` (one realisation per distinct child set the corpus has, or per declared child list) and `optional` in `convert_config`'s 14 → 15 step, merging with a lifted `text.from_attribute` for the same element and attribute
- [x] Remove the `variants` rule kind from the search profile; a current document carrying it is refused by name
- [x] Remove the `optional` rule kind from the search profile; a current document carrying it is refused by name
- [x] Carry the readings-cap diagnostic into `RebuildReport` alongside the realisation findings
- [x] Port `store-build/tests/search_normalized_sequence.rs` to realisations
- [x] Port the profile tests that use `variants`, `optional` or `normalized_from`
- [x] Test: `sic` enters the source sequence and `corr` the normalised one of one string
- [x] Test: normalised search finds "Zeyt" and "Zeit" in `<w norm="Zeit">Zeyt</w>`; diplomatic search finds only "Zeyt"
- [x] Test: `search.diplomatic` listing `norm` puts the value form in the source sequence
- [x] Test: an `@orig` place indexes the attribute in the source sequence and the content in the normalised one
- [x] Test: an optional `supplied` is indexed with and without
- [x] Test: result-set labels and dimension values are unchanged for a corpus with `choice`, including a `corr` before its `sic`
- [x] Test: a segment over the readings cap appears in `RebuildReport`
- [x] Test: a current document with `normalized_from`, `variants` or `optional` is refused naming the key, and a format 14 one with them converts
- [x] Convert `areas/deposit/vre-bridge/inputs/083C/datei.toml` with the lifted rules (its `normalized_from`, `variants` and `optional`), so Keller's shipped config stays current
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

Phase 5 outcome: search strings come from the stored declaration or the TEI default (`core/resources/realisation-tei-default.toml`); each form goes to the source or the normalised sequence by its realisation's diplomatic levels, and so does every break around it; normalised search reads `norm` and `src_norm` with one column filter and dedupes occurrences covering the same text; `normalized_from`, `variants` and `optional` are gone from the profile and lifted by the converter; Keller's shipped config is converter output. Deferred to Phase 6: batching element children in result-set and snippet loading.

#### Phase 6: Snippets, occurrences and landing

### dsp-repository
- [x] Merge matches from the two sequences that cover the same source spans into one occurrence
- [x] Render each snippet whole in the token sequence that matched, independent of the view's levels; only hits highlighted
- [x] Exclude the other sequence's form from the snippet gap logic for a pair across sequences
- [x] Mark the whole place element for a hit in a form the linked page does not display as text
- [x] Make landing marks read the substituting places at the request's selected levels (not the levels without toggles), through the same place rule the painters use
- [x] Test: under a non-default toggle level, the rendered page and its landing marks agree on the substituted text, and the snippet shows the sequence that matched
- [x] Compute `SelectedLevels` before `landing_marks` in `search_service.rs` and pass them in
- [x] Mark a whole element as one range per text node it contains
- [x] Test: a phrase matched in both sequences counts once, with one mark and one snippet
- [x] Test: a hit in `sic` shows `sic` in its snippet whatever level the view selects
- [x] Test: a normalised hit on `@norm` shows the normalised form in its snippet
- [x] Test: a hit in a replaced text marks the whole element
- [x] Test: a hit in an attribute form at level `text` marks the whole element
- [x] Test: a hit in an element written into without a text node marks that element
- [x] Test: a toggle's levels reach the landing page and its marks
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

Phase 6 outcome: landing marks follow the request's toggle levels through the painters' `RealisationRender` and mark the place element for a hit in a form the page does not display as text; a snippet is the token sequence that matched, whole, with only its hits marked (owner decision, PRD REQ-4.4); hiding, replacement and sequence routing each have one owner shared by painters, landing, walker and snippets; matches covering the same source text count once.

#### Phase 7: Documentation and full verification

### dsp-repository
- [x] Add `docs/src/datei/realisation.md` (realisations, places, levels, `level` scopes, substitution, `search.diplomatic`, CSS examples incl. the `:has()` guard)
- [x] Add its entry to `docs/src/SUMMARY.md`
- [x] Document in `docs/src/datei/viewer.md` that tables of a view substituting a reachable non-`text` level are painted live, and the `realisations` part of the prepared-navigation fingerprint (also where `docs/src/datei/images.md` lists what that fingerprint covers)
- [x] Update `docs/src/datei/viewer.md` (text from an attribute, whitespace rules, reader toggles)
- [x] Update `docs/src/datei/whitespace.md` ("A view's whitespace rules")
- [x] Describe in `docs/src/datei/whitespace.md` how spacing treats forms the selected level does not display: they stay in the DOM, the gap rule around them (both sides → one space; left only → dropped when the run displays nothing or left-attaching punctuation follows; inside only → dropped; at a parent edge → as recorded), spaces kept inside text nodes, the CSS display contract (`all` for views showing several forms), and that chunk labels and snippets read the stored text
- [x] Update `docs/src/datei/search-index.md` (Rules, Two token sequences, Readings, Snippets, Landing, Fingerprint)
- [x] Run `just check && just test`; it passes
- [x] Run `bazel query 'tests(//areas/access/datei/...)'`; every new test target is listed (none tagged `manual`)
- [x] Run `eng:test-browser` on a view with a level toggle and substitution; no defect reported
- [x] Phase review: adversarial review of this phase's commits; verified findings fixed before the next phase starts

Phase 7 outcome: `docs/src/datei/realisation.md` documents declarations, levels, the stamp, substitution and search; viewer, whitespace, search-index and architecture pages follow the code; `just check` and the Bazel suite pass (the `check-live-tests-ignored` script self-test fails locally under macOS bash 3.2, untouched by this branch); the browser check on a toggle + substitution fixture passed.

## Acceptance Criteria

- [ ] Every REQ in the PRD (US-1 to US-5) is covered by a phase test; CLI listings are covered by the `RebuildReport` field the test asserts
- [ ] A view with no level selected and no substitution renders the same HTML as before (existing renderer tests unchanged apart from config)
- [ ] A view switches `text` ↔ `norm` with a toggle, with correct spacing in both states
- [ ] Diplomatic search does not find a form that exists only in `@norm` or an editorial element; normalised search does
- [ ] `text.from_attribute`, `normalized_from` and the profile's `variants` / `optional` no longer exist
- [ ] `just check && just test` passes

## Dependencies & Risks

- **CLI output lives in dsp-incubator.** The findings and listings the PRD puts
  "on the CLI" are carried in `RebuildReport` here; the incubator's da-tei CLI
  prints them. Printing the new fields is separate work in that repository.
- **Reconfiguring Keller 083C and the datei-demo configs (alice, gaston-paris)**,
  the vendored-DaTEI bump in dsp-incubator and the before/after comparisons are
  separate config work after this PR; this plan covers dsp-repository only.
- **Index size** grows by one normalised column for the source sequence.

## Risk Analysis & Mitigation

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Spacing regressions in views without levels | M | H | No level selected keeps today's path; existing whitespace tests stay green unchanged |
| Snippets change for hits that relied on view substitution | M | M | Covered by snippet tests; differences are intended (show what matched) |
| Labels / dimension values change when profile kinds leave | M | M | Port with unchanged-output tests before removing the kinds |
| Readings combinations grow | L | M | Pairs across sequences no longer multiply; cap diagnostic carried into the report |

## Success Metrics

- `just check && just test` green.
- The existing renderer and search tests that use no realisation pass without
  change to their expected output.

## References

- PRD: `01-textual-realisation-PRD.md`
- Substitution today: `areas/access/datei/core/src/processing/text_from_attribute.rs:22`
- Render cell pipeline: `areas/access/datei/web/src/viewer/render_chunk.rs:994`
- Gap printing: `areas/access/datei/store/src/viewer/render.rs:243`, `:376`
- Whitespace rules: `areas/access/datei/core/src/processing/whitespace.rs:192`, `:338`
- Toggles: `areas/access/datei/core/src/processing/toggles.rs:62`, `areas/access/datei/web/src/viewer/carried_query.rs:116`
- Search walker: `areas/access/datei/store/src/ir/search_strings/walk.rs:58`, `:652`, `:686`
- Token targets: `areas/access/datei/core/src/ir/search_strings/chars.rs:83`
- Snippets: `areas/access/datei/store/src/ir/search_query/snippets.rs:741`
- Landing: `areas/access/datei/store/src/ir/search_query/landing.rs:171`
- Config doc: `areas/access/datei/store/src/ir/config_doc.rs:63`, `:146`, `:716`
