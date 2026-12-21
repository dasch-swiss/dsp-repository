# Corpus shape — what the data can and cannot be

The assumptions that hold for *every* project, so a feature is designed
against the real range of inputs rather than the convenient one. Read this
before presetting an element, sizing a list, or writing a per-file /
per-element scan.

**Any corpus we have seen is one possible data set, usually a small
subset.** The sample corpora (verse, bibles, prose fixtures, whatever a
demo uses) are illustrations, not the specification. A solution must hold
against **any TEI shape**, valid or not, extended or not, not just the shapes in front of us — if a
design only works because the test corpus happens to have `<l>`, or one
file, or a particular nesting, it is under-specified. When in doubt, treat
the input as "any TEI, at any scale, using any subset of TEI's elements
and elements of its own," and derive specifics from the actual loaded data at runtime.

## Scale

| Thing | Range |
|---|---|
| XML source files in a project | 1 to ~5000 |
| TEI files a view binds | 1 to ~5000 (any subset of the project's files) |
| Occurrences of an element in a corpus | 0 to very many |

**Design implications**
- Never assume "small." A view can bind thousands of files; any list,
  scan, or inventory built over files or elements
  must stay usable at that size (paginate/scope/lazy-load rather than
  render-all, and prefer indexed read-model queries over per-file loops on
  hot paths — though correctness and simplicity still come first).
- "One file" and "5000 files" are both normal. A feature that only makes
  sense for a single file (or only for thousands) is under-specified —
  say which, and why, in its plan.

## Element inventory — what is guaranteed vs. optional

A document is TEI P5. The schema guarantees only a small required tree; the
[TEI Guidelines, *A Gentle Introduction to XML* / *Default Text
Structure*](https://tei-c.org/release/doc/tei-p5-doc/en/html/DS.html) are
the authority.

**Guaranteed to exist** (minimal valid TEI document):

```
<TEI>                          (or <teiCorpus> wrapping one or more <TEI>)
  <teiHeader>
    <fileDesc>
      <titleStmt><title/></titleStmt>
      <publicationStmt>…</publicationStmt>
      <sourceDesc>…</sourceDesc>
  <text>
    <body/>                    (or <group> for a composite text)
```

So the only element names a feature may rely on being present are:
`TEI` (or `teiCorpus`), `teiHeader`, `fileDesc`, `titleStmt`, `title`,
`publicationStmt`, `sourceDesc`, `text`, and `body` (or `group`). Even
here, note the two either/or forks: **`teiCorpus` vs `TEI`** at the top,
and **`body` vs `group`** under `text`.

**Everything else is optional** — `l`, `p`, `div`, `ab`, `lg`, `head`,
`pb`, `lb`, `note`, entities (`persName`, `placeName`, …), and every other
TEI element may occur many times, once, or **not at all**. The element a
given edition uses for its verse/line/paragraph unit is a property of *that
corpus*, not of TEI.

**Design implications**
- **Never hard-code or preset an optional element.** A default of `l` (or
  `p`, or any specific element) is a guess that silently matches nothing on
  a corpus that lacks it — the failure that produced an empty, apparently
  broken render. Derive choices from the *observed* inventory
  (`list_element_names_for_view` and `observed_descendant_elements` in
  `areas/access/datei/store/src/ir/query.rs`, the element tree), or leave the choice unset and make the operator pick.
- If a preset is truly wanted, the only corpus-agnostic anchors are the
  guaranteed elements above (e.g. `text` / `body`) — and even those are
  rarely the right *content* unit. Prefer "no preset, force a pick" over a
  guess.
- Do not assume an element occurs under a particular parent, or at all. A
  containment path or a row element that names an absent element is a valid
  configuration that matches nothing — not an error, but also not a bug in
  the pipeline. Surface emptiness where it helps the operator, never as a
  crash or a guess.

## Where requiredness lives

The code's element catalog (`areas/access/datei/core/src/tei/elements.rs`, `TeiElementDef`) is a
flat list with `is_milestone` / `css_only` / `body_element` flags — it does
**not** encode requiredness. This document is the source of truth for
"which elements are guaranteed"; if a feature needs that distinction in
code, add it deliberately rather than re-deriving it ad hoc.
