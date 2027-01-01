# Textual realisation

A text often carries several forms of one passage: the original spelling and
a regularised one, an error and its correction, an abbreviation and its
expansion, a deletion and what replaces it. A **realisation** is a project's
named choice between such forms. It says where in the encoding the forms are
found, names each form as a **level**, and lets a view, a reader toggle or the
project pick the level to show. Rendering, spacing, search and the landing
marks all read the same declaration.

Scope: project (the declaration), view (the level a view shows), reader (the
level a toggle option binds). Configured: the project configuration
(`datei.toml`). Takes effect: the declaration and the view settings at the
Rebuild (the configuration step); the reader's choice at each request.

The types are in `areas/access/datei/core/src/config/realisation.rs`; the
analysis, level selection and the display rule are in
`areas/access/datei/core/src/processing/realisation.rs`.

## What DaTEI does and does not do

DaTEI never hides a form. Every form of the encoding stays in the page's DOM
as an ordinary `tei-{name}` element. What DaTEI does is **stamp** the levels
the request shows on the edition's wrapper, and the view's CSS decides what
displays ([The level stamp](#the-level-stamp)). Two things follow the level
besides CSS:

- **Substitution** replaces the text of an element with one of its attribute
  values, where the view opts in ([Substitution](#substitution)).
- **Spacing** treats the forms the level does not display as absent, since
  the CSS hides them ([`whitespace.md`](whitespace.md), "Spacing around forms
  a level does not display").

## The declaration

A project declares its realisations in `[[project.realisation]]`:

| Key | Meaning |
|---|---|
| `name` | The realisation's name: lowercase letters, digits and `-`. Unique in the project. |
| `places` | One or more places: the elements the realisation applies to and how each carries its forms. |
| `level` | Optional. The level the project shows: a level name, or `all`. |
| `search` | Optional. `{ diplomatic = ["<level>", …] }`: the levels diplomatic search finds ([Search](#search)). |

A **place** names an element and one of three ways it carries its forms:

| Place | Written | The forms |
|---|---|---|
| value | `{ element = "w", attribute = "norm" }` | The element's own text, and the value of the attribute. |
| pair | `{ element = "choice", forms = ["sic", "corr"] }` | Two or more child elements of the place element, by name. |
| optional | `{ element = "del", optional = true }` | The element's content is present or absent. |

A place states exactly one of `attribute`, `forms` and `optional = true`.
Element, attribute and form names are XML names, optionally prefixed once
(`me:norm`). A pair place applies to an element that has all of its forms as
children; an element that is a form of its parent's pair place is not also an
optional place. Two realisations that declare the same place keep the first;
the other's copy is dropped.

### Levels

A realisation's levels are derived from its places, never written:

| Place | Its levels |
|---|---|
| value | `text` (the element's own text), then the attribute's name |
| pair | the forms' names, in order |
| optional | the element's name (the content shown), then `none` (the element absent) |

A realisation offers the union of its places' levels, first seen first. The
words `all`, `none` and `text` are reserved: no attribute, form or optional
element may carry them. `all` is a selector, never a level: it selects no
level, which leaves every form to the page as recorded.

### Which level a request shows

For each realisation, the first of these that names a level decides:

1. the binding of an active toggle option (`levels` on the option);
2. the view's `view.realisation` `level`;
3. the realisation's `level` in the project;
4. none.

`all` at any step selects no level and ends the search. An unchecked one-option toggle holds
the reserved state `off`; it binds nothing and the search falls through to the
next step. When several active toggles bind
one realisation, the toggle declared first wins; the Rebuild reports that
overlap. A project `level` that names no level of its realisation is ignored.

A view sets `view.realisation` as JSON by realisation name, each entry with an
optional `level` and `substitute`:

```json
{"spelling": {"level": "norm", "substitute": true}, "deletions": {"level": "none"}}
```

A toggle option binds levels by realisation name:

```json
{"name": "diplomatic", "label": "Diplomatic", "levels": {"corrections": "sic"}}
```

A setting or binding that names an undeclared realisation, or a level the
realisation does not have, is refused when the configuration is applied,
naming the view, the toggle and the binding.

## The level stamp

The edition's wrapper (and the TOC panel's) carries one attribute per
realisation that shows a level:

```html
<div class="edition"
     data-datei-level-corrections="corr"
     data-datei-level-deletions="none">
```

The attribute is `data-datei-level-{realisation}="{level}"`. A realisation
that shows no level carries none. The viewer page lists where the wrapper
comes from ([`viewer.md`](viewer.md), "Reader toggles").

The view's CSS turns the stamp into display. Each rule names the stamp, so a
reader's toggle changes what shows without a different markup:

```css
/* corrections: show corr, hide sic */
[data-datei-level-corrections="corr"] tei-sic { display: none; }

/* deletions: at level none the deleted text does not show */
[data-datei-level-deletions="none"] tei-del { display: none; }
```

A `choice` that holds only a `sic` has no `corr` to show instead, and the
rule above would hide its only form. DaTEI treats a pair place as present
only where the parent holds all of its forms, so the CSS asks the same with
`:has()`:

```css
[data-datei-level-corrections="corr"]
  tei-choice:has(tei-corr) > tei-sic { display: none; }
```

A view that shows several forms at once selects `all`, which stamps nothing,
and has no hiding rule. Spacing then stays as recorded.

Levels are presentation, not redaction. Every form stays in the HTML, a
substituted element keeps the text it replaced in `data-datei-form-text`, and
search finds forms by token sequence whatever level a reader holds. Content
that must not be published is withheld in the source, never by a level.

## Substitution

Where the realisation has a value place, a view can show the attribute's
value in place of the element's text: `<w norm="Haus">Hauß</w>` shows `Haus`.
A view opts in per realisation (`"substitute": true` in `view.realisation`).
Substitution applies to value places only, and only where the selected level
is that place's attribute; at `text` the element shows its own text. An
element without the attribute stays as the source has it.

A substituted element:

- keeps its tag and its `data-*` attributes, and gains
  `data-datei-realisation`, `data-datei-level` and `data-datei-form-text`
  (the text it replaced);
- shows one text, the attribute's value, in place of its text and of the
  text-bearing inline markup inside it; an empty value leaves no text;
- keeps, after the value and in source order, the milestone elements `lb`,
  `pb`, `cb`, `milestone` and `gb`, and `anchor`, `note` and `ptr`, with
  everything inside them, and the label inserts and images of the element.

Every printer substitutes: text slots, grid cells, table slots, band cells
and file-driven cells. Parts that read the source text keep it: labels, sort
keys, fields, the finder and link values. The whitespace rules run after the
substitution and decide on the substituted text ([`whitespace.md`](whitespace.md)).

The Rebuild reports a view that opts in on a realisation with no value place
(the opt-in is ignored) and on a realisation for which the view resolves no
level without toggles (none set, or `all`) and no toggle option binds a
named level for it.

## Search

Search reads the same declaration ([`search-index.md`](search-index.md), "The
realisation declaration"). It decides, per form, which of the two token
sequences reads it:

| Place | Source sequence | Normalized sequence |
|---|---|---|
| pair | each form diplomatic search finds | each form it does not find; and each form it finds too, where the place has no form it does not find |
| optional | the content, where diplomatic search finds the element's level | the content, always |
| value | the element's text where diplomatic search finds `text`, else the attribute's value where it finds the attribute's level | the attribute's value where it finds `text`, else the element's text |

Forms of one place that enter the same sequence are the readings of a variant
point; forms that enter different sequences are one search string. So the
content of an optional element diplomatic search finds (`del`) is present in one
reading and absent in another, and a passage with any number of `supplied` is
one string.

**Which forms diplomatic search finds.** A realisation's `search.diplomatic`
lists them by level name and replaces the default. Without it, the default
is read from the TEI element and form names:

- a pair place: every form except `corr`, `reg`, `expan`, `ex`, `supplied` and
  `me:norm`;
- an optional place: the level `none`, and the element's level unless the
  element is one of the editorial names above (`supplied`);
- a value place: `text`, unless the attribute is `orig`; the attribute's level
  only for an attribute named `orig`.

A `search.diplomatic` level the realisation does not have is ignored and
reported.

**A project that declares none.** Search then reads a built-in TEI
declaration: `choice` as `sic|corr`, `abbr|expan` and `orig|reg`, `subst` as
`del|add`, `app` as `lem|rdg`, and the optional elements `del`, `add`,
`supplied` and `surplus`. That declaration sets no level, so it changes no
rendering. A project that declares any realisation uses its own declaration
alone.

**What the Rebuild reports.** `apply_config` (the configuration step of the
Rebuild) returns the declaration's findings, the levels diplomatic search finds in
each realisation, and each view's level per realisation with no toggle
deciding (the view's setting, else the project's, else none). The findings
are: a place declared twice, a project `level` or a `search.diplomatic` level
the realisation lacks, places that give different level sets, two toggles of
one view binding one realisation, and the two substitution cases above. The
findings are returned by `apply_config`.

Snippets show the whole window in the token sequence that matched, whatever
level the view shows. The landing marks follow the request's toggles and mark
what the page shows at them ([`search-index.md`](search-index.md), "Snippets"
and "Landing").

## Prepared navigation

The prepared navigation's fingerprint has a `realisations` part: the
project's declaration, level included. A table of a view in which a declared
realisation can show a level other than `text` (the view's level, the
project's, or one a toggle option binds) is painted live instead of prepared,
whether or not the view substitutes
([`viewer.md`](viewer.md), "Prepared rows").

## A complete example

```toml
[[project.realisation]]
name = "spelling"
places = [{ element = "w", attribute = "norm" }, { element = "pc", attribute = "norm" }]

[[project.realisation]]
name = "corrections"
places = [{ element = "choice", forms = ["sic", "corr"] }]
level = "corr"

[[project.realisation]]
name = "abbreviations"
places = [{ element = "choice", forms = ["abbr", "expan"] }]
search = { diplomatic = ["abbr", "expan"] }

[[project.realisation]]
name = "deletions"
places = [{ element = "del", optional = true }]

[[views]]
name = "reading"
label = "Reading text"
split = []
tables = []

[[views.config]]
key = "view.realisation"
value = '{"spelling": {"level": "norm", "substitute": true}, "deletions": {"level": "none"}}'

[[views.config]]
key = "view.toggles"
value = '[{"name": "form", "label": "Form", "default": "regular", "options": [{"name": "regular", "label": "Regularised", "levels": {"spelling": "norm", "corrections": "corr"}}, {"name": "source", "label": "As written", "levels": {"spelling": "text", "corrections": "sic"}}]}]'
```

In this project:

- `spelling` offers the levels `text` and `norm` (the `pc` place adds
  nothing). The `reading` view substitutes it: at `norm` every `w` and `pc`
  that carries `@norm` shows it in place of its text.
- `corrections` offers `sic` and `corr`; the project shows `corr`. The
  `form` toggle holds `regular` by default, which binds `spelling=norm` and
  `corrections=corr`; choosing `source` binds `text` and `sic`. The toggle's
  binding wins over the view's and the project's levels.
- `abbreviations` offers `abbr` and `expan`; the view sets no level and the
  project none, so the realisation stamps nothing and the CSS shows both.
  Diplomatic search finds both forms.
- `deletions` offers `del` and `none`; the view shows `none`, so the view's
  CSS hides every `tei-del`.

The view's CSS carries the hiding rules:

```css
[data-datei-level-corrections="corr"] tei-choice:has(tei-corr) > tei-sic { display: none; }
[data-datei-level-corrections="sic"]  tei-choice:has(tei-sic) > tei-corr { display: none; }
[data-datei-level-deletions="none"] tei-del { display: none; }
```

## Older configuration formats

The configuration converter (`convert_config`,
`areas/access/datei/store-build/src/ir/convert_config.rs`) brings a document
of an older format to the current `CONFIG_FORMAT_VERSION`
(`areas/access/datei/store/src/ir/config_doc.rs`). It lifts:

- a view's `text.from_attribute` rules into one value-place realisation per
  distinct element and attribute across all views, named `{element}-{attribute}`
  (lowercased, every other character as `-`; a name another realisation holds
  gets `-2`, `-3`, ...), with `{"level": "<attribute>", "substitute": true}`
  merged into the entries the view's `view.realisation` already has; the old
  key is dropped;
- a search profile's `normalized_from` into a value place `{element}/@{attribute}`
  (in the realisation the `text.from_attribute` lift made for the same pair,
  else a new one), `variants` rules into pair places and `optional` rules into
  optional places, and removes the rule kinds. A `variants` rule's place has the
  elements its child roles name as `reading` when there are two or more of
  them, else the TEI pairs of the element (`choice`: `sic|corr`, `abbr|expan`,
  `orig|reg`; `subst`: `del|add`; `app`: `lem|rdg`); an element with neither is
  a leftover. Each place is a realisation of its own, named as the TEI default
  declaration names it, else `{element}-{forms}` or `{element}-optional`; a
  place another realisation already declares is not made twice. A rule keeps its
  `trim`, `inner_whitespace`, `qualifier` and `omit` children, with kind `join`
  where it had `variants` or `optional`, and is dropped when nothing but its
  element and predicates is left. A rule's `attr` or `ancestor` predicate does
  not carry over: the place applies wherever the element occurs, and the
  converter reports the rule as a leftover.

A document with no stored search profile lifts nothing, and gets the TEI
default declaration's behaviour. One that lifts `text.from_attribute` and has
no profile also gets the TEI default's realisations.
