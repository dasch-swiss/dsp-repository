---
title: "DaTEI: textual realisation, one module for rendering, toggles and search"
date: 2026-12-16
author: "Dominique Steinbach"
status: reviewed
linear: DEV-8503
repositories: [dsp-repository, dsp-incubator]
---

# DaTEI: textual realisation

## Context

Many places in a TEI edition have more than one form: a word as written and
its normalised spelling (`<w norm="Zeit">Zeyt</w>`), an error and its
correction (`choice/sic|corr`), an abbreviation and its expansion
(`choice/abbr|expan`), a deletion and an addition (`subst/del|add`), a
standalone deletion that a reader may want to read past (`del`).

DaTEI (`areas/access/datei`) handles such places with four separate
mechanisms, and rendering and search each decide on their own which form
counts:

| Mechanism | Where | What it does |
| -- | -- | -- |
| Value variants | `core/src/ir/view_spec.rs`, `core/src/processing/label_generator.rs` | inserts generated text at the start or end of an element (labels) |
| `text.from_attribute` | `core/src/processing/text_from_attribute.rs` | replaces an element's content with one attribute's value, for a whole view |
| CSS per toggle state | edition styles, keyed on `data-datei-toggle-{name}` | hides the forms not wanted |
| Search variant points | `core/src/ir/search_strings/readings.rs`, `docs/src/datei/search-index.md` ("Readings", "Two token sequences") | readings from rules with the kinds `variants` / `optional`; `normalized_from` feeds an attribute into the normalised token sequence |

The consequences:

- **A toggle cannot change the text.** `text.from_attribute` has no condition,
  so an edition that wants "as written ↔ normalised" in one view (the eHKKA
  *Ansicht*) needs two views. The CSS workaround (`::before { content:
  attr(data-norm) }`) gives text that cannot be selected, copied or found with
  the browser's find, is read inconsistently by screen readers, and is spaced
  for the original text.
- **Spacing is decided once per view.** Whitespace rules (`whitespace.rules`,
  per view, `core/src/processing/whitespace.rs`) skip hidden elements only by a
  static `look_past` list of element names. Where a toggle switches which form
  CSS hides, spacing is right in at most one state ("X ," next to a hidden
  `rdg`).
- **Search and rendering are configured twice**, in different vocabularies, and
  can disagree about which forms exist.

### Behaviour this PRD changes

- **A toggle selects levels.** Today a toggle defines no rules of its own; what
  a state does lives in CSS on `data-datei-toggle-*` and in table conditions
  through `param()`. A toggle option now also selects levels (US-3), because a
  state must change the text itself (DEV-8051), which CSS cannot do: generated
  text is not selectable or findable, and spacing is decided for the other
  form. The state's URL parameter, its carrying, the `data-datei-toggle-*`
  stamp and `param()` stay unchanged, and toggles still do not change search
  matches or snippets.
- **One declaration instead of two settings.** Today the view's rendering rule
  `text.from_attribute` and the search profile's `normalized_from` are set
  independently, and keeping them consistent is left to the editor. They become
  one project declaration (US-1), because with toggles and every form indexed,
  two separately kept settings would have to agree for every form and level.

## Principle

**TEI provides the semantics, DaTEI carries them into the DOM, and the view
designs freely.** The project declares *how* each place can be realised. It
never imposes *what is displayed*: a level selected for the project is only
a baseline for views that select none, and every view and toggle can override
it. Styling is not limited.

## Name and terms

**Textual realisation** in user and operator documentation; `realisation` as
the module name. Borrowed from linguistics, where an abstract unit is
*realised* by concrete forms (a grapheme by its allographs, a lexeme by its
word-forms).

- **Realisation** — a dimension in which places in the text take different
  forms (e.g. spelling, corrections, abbreviations, revisions, deletions).
  Declared once per project.
- **Place** — where a realisation applies: an element selector, plus either an
  attribute (value kind), the child elements that hold the forms (element
  kind), or `optional = true` (the element or nothing).
- **Level** — one option of a realisation. Levels are selected **per
  realisation**, never one level across all realisations.
- **Form** — the text of one level at one place. Its **kind** says where it
  comes from:
  - **element** — a child element (`choice/orig|reg`, `sic|corr`,
    `abbr|expan`, `subst/del|add`, `app/lem|rdg`, MENOTA `me:facs|dipl|norm`),
    or, for an optional place, the element itself or nothing;
  - **value** — an attribute of the element (`@norm`, `@orig`, `num/@value`);
  - **lookup** and **computed format** — a pointer resolved through a table
    (`g/@ref` → `charDecl`, `@ref`/`@key` → register) or a value formatted by
    a pattern (a date written out). Not built here (see Scope), but the core
    accepts them.

**Level names are derived mechanically**, not chosen by the project:

| Source of the form | Level name |
| -- | -- |
| the element's own content | `text` |
| an attribute (value kind) | the attribute's name: `norm`, `orig`, `value` |
| a child element (element kind) | the child's name: `sic`, `corr`, `abbr`, `expan`, `del`, `add` |
| an optional element | the element's name, and the reserved `none` |
| glyph mappings, registers (later) | the source's `mapping/@type`; the register entry's element name (plus `@type`) |
| computed formats (later) | named by the project — the only exception |

Styling hooks are therefore the same across projects. Reserved words: `all`
(no level selected) and `none` (an optional element absent), beside a toggle's
existing `off`. No TEI element or attribute has these names.

## Scope

**In this PRD:**

1. A project-level declaration of realisations for the value and element kinds,
   including optional elements.
2. Level selection per realisation (`level`, at project, view and toggle-option
   scope); stamped on the element that carries the view's toggle states;
   spacing follows the selected level.
3. Substitution, opt-in per view and per value realisation, including writing a
   form into an element without text (DEV-8506).
4. A toggle option selects a level (DEV-8051).
5. Search indexes every form from the declaration; which forms diplomatic
   search finds follows TEI by default (`search.diplomatic` overrides it); snippets show what matched; the linked page and
   its landing marks follow the selected levels.
6. `convert-config` lifts an existing configuration to the new format,
   replaced rules included.

**Requirements on the core only**, built later in their own issues (DEV-8501
glyphs, DEV-8504 formatted values, DEV-8505 registers): the declaration accepts
further kinds without changing the shape of the view, toggle or search
configuration, and computed forms are always written as
`data-datei-form-{level}` attributes, with or without substitution.

## Goals

1. One declaration per project feeds rendering, toggles and search.
2. Styling stays free: without substitution the HTML is what DaTEI renders
   today, and the view shows one form, several, or a tooltip, in CSS.
3. A view can opt in to substitution per realisation: the element's text
   becomes the selected form, and the element and the DOM stay the same apart
   from that text and DaTEI's own `data-datei-*` attributes.
4. One view can switch levels with a toggle, with correct spacing in every
   state.
5. Search finds every form; the reader's search settings decide whether
   editorial forms count.

## Core features

### Declaration (project)

```xml
<w norm="Zeit">Zeyt</w> <w norm="Vergangen">Ver-<lb break="no"/>gangen</w>
<choice><sic>Zeyt</sic><corr>Zeit</corr></choice>
<choice><abbr>Hr.</abbr><expan>Herr</expan></choice>
<subst><del>schrieb</del><add>schreibt</add></subst>
<l>geht <del>doch</del> nicht</l>
```

```toml
[[realisation]]
name = "spelling"
places = [ { element = "w", attribute = "norm" }, { element = "pc", attribute = "norm" } ]

[[realisation]]
name = "corrections"
places = [ { element = "choice", forms = ["sic", "corr"] } ]
level = "corr"

[[realisation]]
name = "abbreviations"
places = [ { element = "choice", forms = ["abbr", "expan"] } ]

[[realisation]]
name = "revisions"
places = [ { element = "subst", forms = ["del", "add"] } ]

[[realisation]]
name = "deletions"
places = [ { element = "del", optional = true } ]
```

The syntax is illustrative; its exact shape is settled in the plan.

### Level selection (view, toggle)

A realisation's level is selected by precedence: the active toggle option, else
the view's `level`, else the project's `level`, else none. A view or toggle
option sets `all` to select none (e.g. a view that prints `sic` and `corr`
side by side). The
selected level is stamped on the element that carries the view's toggle
states (the unit wrapper):

```html
<div … data-datei-level-corrections="corr" data-datei-level-spelling="norm">
```

```css
[data-datei-level-corrections="corr"] tei-sic { display: none }
[data-datei-level-spelling="norm"] tei-w[data-norm]::after { content: " (" attr(data-norm) ")" }
```

A selected level never hides or removes anything; CSS decides what is shown.
It decides what DaTEI treats as displayed: the stamp above, spacing (as if
only that level's form were present), landing marks, and, where the view
substitutes, the printed text. Where no level is selected, all of this stays as
today. For a pair that misses one child in the source (`<choice><sic>…</sic></choice>`),
CSS can guard against hiding the only form with `:has()`, e.g.
`tei-choice:has(tei-corr) > tei-sic`; spacing already treats such an element as
having no level (REQ-1.11).

### Substitution (view, opt-in)

```html
<!-- without substitution: as today -->
<tei-w data-norm="Zeit">Zeyt</tei-w>
<!-- with substitution at level norm -->
<tei-w data-norm="Zeit" data-datei-realisation="spelling" data-datei-level="norm"
       data-datei-form-text="Zeyt">Zeit</tei-w>
```

A view opts in where it needs what CSS cannot give: copyable and findable text,
correct spacing around changed text, visible search highlights, forms only DaTEI
can compute. Substitution replaces the text and text-bearing markup inside the
element with plain text; nested milestones, notes, pointers and label inserts
stay, after the substituted text, so page markers, note numbering, links and
labels stay correct.
Element forms are never substituted: their `tei-` elements are the hooks.

### Search

Every form of every level is indexed. Per realisation, `search.diplomatic`
lists the levels that **diplomatic search** finds; **normalised search** finds
every level. The default comes from TEI: diplomatic search finds the witness
text, not the forms TEI marks as the editor's.

| Level | Diplomatic search (default) |
| -- | -- |
| `text`; `sic`, `orig` (element), `abbr`, `am`, `add`, `del`, `surplus`, `unclear`, `lem`, `rdg`, `me:facs`, `me:dipl` | finds it |
| `corr`, `reg`, `expan`, `ex`, `supplied`, `me:norm` | does not |
| attribute forms (`norm`, `value`, …; later lookup and computed forms) | does not |
| `orig` as an attribute (TEI: "the original string") | finds it; the element's `text` level is then the editor's and is not found |

```toml
[[realisation]]
name = "abbreviations"
places = [ { element = "choice", forms = ["abbr", "expan"] } ]
search = { diplomatic = ["abbr", "expan"] }   # overrides the default ["abbr"]
```

The field names what it controls: only search reads it, painting never does.
A level diplomatic search finds enters the source token sequence; the others
enter the normalised sequence only.

Diplomatic search reads the source sequence; normalised search reads both
sequences, so witness text is found under every setting.
`<persName ref="#gk">G.K.</persName>` (later, with registers) is found by "G.K."
under both settings and by "Gottfried Keller" under normalised search only. The
search profile keeps configuring only the comparison (character forms, case,
typo tolerance, spelling substitutions, separators, `omit`, `join`).

### Conversion

`convert-config` lifts a configuration of the previous format:
`text.from_attribute`, `normalized_from` and the search `variants` / `optional`
rules become realisations, and what it lifted is listed on the CLI. The lift's
details are implementation decisions; no edition is in production yet.

## Repository impact

**dsp-repository** (`areas/access/datei`)

- **Core:** one realisation module for the declaration, level names, level
  selection and forms; it replaces today's substitution rule and feeds
  spacing, toggle validation and the search readings.
- **Config and store:** the config format and schema versions go up; the
  replaced rules are removed and an older config format is refused; the search
  index build reads the declaration.
- **Rendering surfaces:** unit text, table cells, popovers and the landing page
  of a search result take the selected levels; the carried toggle state
  resolves to levels.
- **Developer documentation:** a "Textual realisation" page; the search and
  viewer pages updated.

**dsp-incubator**

- Bump the vendored DaTEI; convert the datei-demo configs (alice,
  gaston-paris) with `convert-config` for the before/after review.

Keller 083C's configuration lives in `083C-eHKKA`; converting it is separate
work after this PRD lands.

## User stories

### US-1: Declare realisations once per project

As an edition operator, I want to declare each realisation, with its places and
where each form comes from, once in the project configuration, so that
rendering, toggles and search all read the same forms.

- REQ-1.1 (Ubiquitous): DaTEI shall read realisations from the project configuration, each with a name and one or more places, where a place is an element selector plus either an attribute (value kind), the names of the child elements that hold the forms (element kind), or `optional = true` (optional kind).
- REQ-1.2 (Ubiquitous): DaTEI shall derive each level's name from where its form comes from: `text` for the element's own content, the attribute's name for a value form, the child element's name for an element form.
- REQ-1.3 (Ubiquitous): Rendering, toggles and the search index build shall take their forms from the realisation declaration only.
- REQ-1.4 (Unwanted-behaviour): If an element matched by a place lacks the declared attribute, then DaTEI shall treat that element as having only the `text` level for that realisation.
- REQ-1.5 (Unwanted-behaviour): If two realisations declare the same place, then `apply-config` shall report the conflict on the CLI and apply the first declaration.
- REQ-1.6 (Optional): Where a further kind is added (lookup, computed format), the declaration shall accept it without changing the shape of the view, toggle or search configuration.
- REQ-1.7 (Optional): Where a realisation sets a `level`, DaTEI shall select that level in every view that selects none.
- REQ-1.8 (Unwanted-behaviour): If a realisation's `level` names a level the realisation does not have, then `apply-config` shall report it on the CLI and ignore it.
- REQ-1.9 (Optional): Where a place sets `optional = true`, DaTEI shall give the realisation two levels: the element's name and the reserved level `none`.
- REQ-1.10 (Ubiquitous): DaTEI shall assign an element's children to a pair place (one with `forms`) before an optional place.
- REQ-1.11 (Unwanted-behaviour): If an element matched by a place lacks the form of the selected level, then DaTEI shall treat that element as having no level selected.
- REQ-1.12 (Unwanted-behaviour): If a realisation's name is not unique in the project or uses characters other than lowercase `a-z`, `0-9` and `-`, then `apply-config` shall refuse the config; the name is used verbatim in `data-datei-level-{name}` and is never shown to readers.
- REQ-1.13 (Unwanted-behaviour): If the places of one realisation give different sets of levels, then `apply-config` shall report the realisation and its places' levels on the CLI.

### US-2: A view selects levels, spacing follows them, substitution is opt-in

As an edition operator, I want each view to take the project's levels or
override them, and to opt in to printing an attribute form, so that spacing,
snippets and the printed text fit what the view displays while its HTML
otherwise stays as today.

- REQ-2.1 (Ubiquitous): The viewer shall select a realisation's level by precedence: the active toggle option, otherwise the view's `level`, otherwise the realisation's project `level`, otherwise no level.
- REQ-2.2 (Optional): Where a view sets `all` for a realisation, the viewer shall select no level for it.
- REQ-2.3 (State-driven): While a level is selected for a realisation, the viewer shall stamp it as `data-datei-level-{realisation}="{level}"` on the element that carries the view's toggle states.
- REQ-2.4 (State-driven): While a level is selected for a realisation, the viewer shall decide spacing, both the gaps recorded at load and the view's whitespace rules, as if only the selected level's form were present.
- REQ-2.5 (State-driven): While no level is selected for a realisation, the viewer shall emit its elements as today and decide spacing with all forms present.
- REQ-2.6 (Optional): Where a view opts in to substitution for a value realisation, the viewer shall replace each matched element's content with the selected level's form.
- REQ-2.7 (State-driven): While substitution replaces an element's content, the viewer shall keep the replaced text as `data-datei-form-text`.
- REQ-2.8 (State-driven): While substitution replaces an element's content, the viewer shall stamp `data-datei-realisation` and `data-datei-level` on the element.
- REQ-2.9 (State-driven): While substitution is on and the selected level is `text`, the viewer shall emit the element as today.
- REQ-2.10 (Unwanted-behaviour): If the selected form is empty, then the viewer shall emit the element without content.
- REQ-2.11 (Unwanted-behaviour): If a matched element has no text node, then the viewer shall write the selected form into it.
- REQ-2.12 (Unwanted-behaviour): If a view opts in to substitution for an element realisation, then `apply-config` shall report on the CLI that element forms are CSS-only, and ignore the opt-in.
- REQ-2.13 (Unwanted-behaviour): If a view opts in to substitution for a realisation where no level is selected, then `apply-config` shall report it on the CLI.
- REQ-2.14 (Event-driven): When `apply-config` runs, it shall list each view's resolved level per realisation on the CLI.
- REQ-2.15 (State-driven): While substitution replaces an element's content, the viewer shall keep the nested milestones (`lb`, `pb`, `cb`, `milestone`, `gb`, `anchor`), `note` and `ptr` elements and label inserts.
- REQ-2.16 (State-driven): While a level is selected for a realisation, the viewer shall treat each of its forms that the level does not display, with everything nested inside, as absent for spacing, whatever levels nested realisations select.
- REQ-2.17 (Ubiquitous): The viewer shall emit element forms and optional elements in the DOM at every level, and leave hiding them to the view's CSS via the wrapper stamp.
- REQ-2.18 (Ubiquitous): The viewer shall apply the same selected levels, spacing and substitution on every surface that paints a view's text (unit text, table cells, popover slots).
- REQ-2.19 (State-driven): While substitution keeps nested elements, the viewer shall place them after the substituted text, in source order.
- REQ-2.20 (State-driven): While an element shows a form written into it without a source text node, landing marks on that form shall cover the whole element.

### US-3: A toggle option selects a level

As a reader, I want to switch a view between levels with a toggle (e.g. as
written ↔ normalised), so that one view serves both readings. As an edition
operator, I bind toggle options to levels.

- REQ-3.1 (Optional): Where a toggle option names a level of a realisation, or `all`, the viewer shall select that level, or no level, while the option is active.
- REQ-3.2 (Optional): Where a toggle option names levels for several realisations, the viewer shall select each of them while the option is active.
- REQ-3.3 (State-driven): While a toggle selects a level for a realisation, the viewer shall use it instead of the view's and the project's `level`.
- REQ-3.4 (State-driven): While a toggle is at its reserved `off` option, the viewer shall select no level from that toggle.
- REQ-3.5 (Ubiquitous): The viewer shall resolve the selected level from the toggle's URL parameter, so that every level of a view has its own URL.
- REQ-3.6 (Unwanted-behaviour): If a toggle option names a realisation or level that the declaration does not have, then `apply-config` shall refuse the config and name the view, the toggle and the binding.
- REQ-3.7 (Unwanted-behaviour): If two toggles of one view bind the same realisation, then `apply-config` shall report the overlap on the CLI.
- REQ-3.8 (Unwanted-behaviour): If two active toggle options select different levels for the same realisation, then the viewer shall apply the option of the toggle declared first.
- REQ-3.9 (Ubiquitous): The viewer shall treat a toggle option as active when the URL selects it, or else when it is the toggle's default option, unless it is `off`.

### US-4: Search finds every form and shows what it found

As a reader, I want to find a word in any of its forms, decide with the search
settings whether editorial forms count, and see in each snippet exactly what
matched, so that I understand why something is found or not and can tune the
settings. As an edition operator, I declare forms once and do
not configure search separately.

- REQ-4.1 (Ubiquitous): The search index build shall index the form of every level of every realisation.
- REQ-4.2 (Ubiquitous): The search index build shall take its variant points from the realisation declaration instead of the search profile's `variants` / `optional` rules and `normalized_from`.
- REQ-4.3 (Event-driven): When a reader searches, search shall return a hit for a query that matches a form indexed in the token sequence the reader's settings search.
- REQ-4.4 (Ubiquitous): Search shall render each snippet in the reading and token sequence that matched, whatever levels the view selects, so that a snippet always shows what was found.
- REQ-4.5 (Event-driven): When a reader opens a search result from a view with an active toggle, the viewer shall render the linked unit and its landing marks with the toggle's levels.
- REQ-4.6 (Unwanted-behaviour): If a hit lies in a form that the linked page does not display as text (an element form at another level, a replaced text, or an attribute form), then the landing mark shall mark the place element.
- REQ-4.7 (Unwanted-behaviour): If a segment's forms exceed the readings cap (`READINGS_CAP`), then the search index build shall report the segment on the CLI.
- REQ-4.8 (Ubiquitous): The search index build shall index a level that diplomatic search finds in the source token sequence, and every other level in the normalised token sequence only.
- REQ-4.9 (Ubiquitous): DaTEI shall derive the default levels diplomatic search finds from TEI: the `text` level and witness element forms, not TEI's editorial elements (`corr`, `reg`, `expan`, `ex`, `supplied`, `me:norm`) and not attribute forms.
- REQ-4.10 (Ubiquitous): DaTEI shall treat an `@orig` attribute as a form diplomatic search finds, and the element's `text` level as one it does not.
- REQ-4.11 (Optional): Where a realisation sets `search.diplomatic`, DaTEI shall use that list of levels instead of the default for that realisation.
- REQ-4.12 (Event-driven): When `apply-config` runs, it shall list on the CLI the levels diplomatic search finds for each realisation.
- REQ-4.13 (Ubiquitous): The search profile shall keep configuring the comparison (character forms, case, typo tolerance, spelling substitutions, separators, `omit`, `join`) and no longer the strings to index.
- REQ-4.14 (Ubiquitous): Normalised search shall match a query against both the source and the normalised token sequence, with the normalised comparison.
- REQ-4.15 (Ubiquitous): The search index build shall place a place's form that diplomatic search finds and its form that only normalised search finds in the two token sequences of one search string.
- REQ-4.16 (Ubiquitous): Search shall count matches in both token sequences that cover the same source text as one occurrence, with one mark and one snippet.
- REQ-4.17 (Ubiquitous): The search index build shall produce separate readings only for forms of one place that enter the same token sequence (e.g. `subst/del|add`, `app/lem|rdg`, an optional `del`).

### US-5: `convert-config` lifts existing configurations

As an edition operator, I want `convert-config` to lift my existing
configuration to the new format, so that I do not rewrite it by hand.

- REQ-5.1 (Event-driven): When `convert-config` converts a configuration of the previous format, it shall write a configuration of the new format in which the replaced rules (`text.from_attribute`, `normalized_from`, the search `variants` / `optional`) are expressed as realisations.
- REQ-5.2 (Event-driven): When `convert-config` lifts replaced rules, it shall list on the CLI the realisations it created.

## Constraints

- The HTML contract stays: `tei-{name}` elements and carried-over
  `data-{name}` attributes are unchanged; DaTEI's own attributes are
  `data-datei-*`.
- No changes to source XML.
- Levels resolve at render time, per request, after the toggle state; nothing is
  stored per level.
- The config format and store schema versions go up; `convert-config` lifts
  older documents. Search changes enter the index fingerprint, so indexes are
  rebuilt.
- Findings go to the CLI first and are reported, not blocking; only invalid
  config syntax, an older config format (convert it first) and invalid toggle
  definitions (including level bindings) stop `apply-config`.
- The readings cap (`READINGS_CAP`) stays; every form is still indexed, and an
  overflow is reported on the CLI (REQ-4.7).

## Success criteria

- Keller 083C, the datei-demo samples alice and gaston-paris, and DaTEI's test
  fixtures convert with `convert-config` and render.
- Before/after comparisons of visible text and search hits are reviewed;
  differences are accepted where they are more correct. The comparisons verify
  the work; they are not a feature.
- A view with no level selected and no substitution renders the same HTML as
  before.
- One view switches between `text` and `norm` with a toggle, with correct
  spacing in both states.
- Diplomatic search does not find a form that exists only in `@norm` or in an
  editorial element; normalised search does.
- `text.from_attribute`, `normalized_from` and the search `variants` /
  `optional` rules are no longer configured separately.

## Out of scope

- A Configurator UI for realisations, levels or toggle bindings.
- Glyphs (DEV-8501), formatted values (DEV-8504) and registers (DEV-8505),
  beyond the requirements on the core.
- Hyphen joining across `lb[@break="no"]` in bare text
  (`Ver-<lb break="no"/>gangen`): no element or attribute holds the joined
  form, so it is not a realisation; it is a display joining rule, like the one
  search already has. Where the encoding gives a form (`<w norm="Vergangen">`,
  `choice/orig|reg`), it is an ordinary realisation and in scope.
- Tooltip and popover UI.
- Changes to value-variant labels.
- A search filter by level.
- Converting Keller in `083C-eHKKA` (a `convert-config` run there).

## Open questions

- The exact config syntax: `[[realisation]]`, `places`, `forms`, `optional`,
  `level`, `search.diplomatic`, and the view and toggle settings.
