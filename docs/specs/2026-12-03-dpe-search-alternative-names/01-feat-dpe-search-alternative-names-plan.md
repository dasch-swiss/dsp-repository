---
title: "feat: DPE project search matches alternative names and ignores accents"
type: feat
date: 2026-12-03
author: "Balduin Landolt"
status: implemented
repository: dasch-swiss/dsp-repository
linear: DEV-8182
---

# feat: DPE project search matches alternative names and ignores accents

## Overview

The project search on `/dpe/projects` matches a project's name, short description, shortcode and
status, case-insensitively, by substring. This plan adds the project's alternative names to the
searched fields and makes every comparison ignore diacritics. One phase, one PR, one commit.

## Problem Statement / Motivation

- Projects keep their shortname in `alternativeNames` today (e.g. "Proto4DigEd", "ugofoscolo").
  A visitor who types the shortname finds nothing.
- A visitor who types "reisbuchlein" does not find "Reisbüchlein"; "editer" does not find
  "éditer". Plain `to_lowercase` keeps the accents.

## Proposed Solution

All in `areas/access/dpe/web/src/domain/projects.rs`, `filter_and_paginate` (the search match,
lines 93-100), the one code path behind the projects page, the results fragment and the
autocomplete fragment (`list_projects` → `filter_and_paginate`).

1. A private `fold(text: &str) -> String`: lowercase, Unicode canonical decomposition (NFD),
   combining marks dropped. Built on the `unicode-normalization` crate
   (`UnicodeNormalization::nfd`, the free function `unicode_normalization::char::is_combining_mark`),
   as `areas/access/cpe/store-build/src/generic/slug.rs` already does (that one uses NFKD; NFD here
   leaves compatibility forms alone). Order: lowercase, NFD, drop marks.
   The doc comment says that letters without a decomposition (ß, ø, æ, đ, ł) stay as they are, and
   that every combining mark is dropped (Arabic and Indic marks too), which loosens matching in
   those scripts but cannot hide a match since both sides fold alike.
2. The query is folded once, before the project loop (replaces `search_lower`).
3. Per project, `fold` each searched field and test `contains(&query)`:
   name, short description, shortcode, status (`as_str()`), and every value of every
   `Multilingual` in `project.alternative_names` (`iter().flatten().flat_map(|m| m.values())`),
   all languages. `||` short-circuits, so later fields are folded only when earlier ones miss.
4. `areas/access/dpe/web/BUILD.bazel`: add `@crates//:unicode-normalization` to `dpe_web`'s deps.
   The `crate.spec` exists in `MODULE.bazel` (0.1.25); no new spec, no repin unless the build
   demands it.

Out of scope: a shortname metadata property, searching any other metadata field, any change to
how results are displayed, match highlighting.

## Technical Considerations

- **Performance.** The corpus is a few hundred projects; folding a handful of short strings per
  project per keystroke is negligible. No precomputed folded index in the corpus cache: that
  would touch `dpe-core` for no measurable gain.
- **Empty query** stays "match all"; it is checked on the folded query (a query of only
  combining marks folds to empty and matches all, which is harmless).
- **Sorting** stays on `name.to_lowercase()`; not part of this change.
- **No UI change**: the markup is unchanged, so no accessibility section is needed.

## Implementation Approach

Tests first, in the `tests` module of `projects.rs`, using `make_project`/`default_project` and
setting `alternative_names` on the returned value:

- [x] Test: a query matching an alternative name stored under `"en"` finds the project
  (catches alternative names not being searched)
- [x] Test: a query matching an alternative name stored only under `"de"` finds the project
  (catches searching only the English or the first value)
- [x] Test: query without accents ("reisbuchlein") finds a project whose name has them
  ("Reisbüchlein") (catches the field not being folded)
- [x] Test: accented query ("éditer") finds a project whose short description has none
  ("editer") (catches the query not being folded)
- [x] Test: a decomposed query ("Reisbu\u{308}chlein") finds a precomposed field (catches folding
  without normalization)
- [x] Test: "strasse" does not find "Straße" (pins the documented limitation)
- [x] Test fixtures: queries that occur nowhere but the field under test (`make_project` sets
  `short_description = "desc of {name}"` and shortcode = name), plus a second project the query
  must not return
- [x] Test: with `alternative_names: None`, a non-matching query still returns no result and a
  matching name still matches (catches a panic or a false positive on the `None` case)
- [x] Add `@crates//:unicode-normalization` to `dpe_web` deps in `areas/access/dpe/web/BUILD.bazel`
- [x] Add `fold` with its doc comment (NFD, marks dropped, lowercase; ß/ø/æ unchanged)
- [x] Fold the query once and match all five fields through `fold` in `filter_and_paginate`
- [x] `bazel test //areas/access/dpe/...` passes
- [x] `just fmt`, then `just check` and `just test` pass
- [x] Docs: no page in `docs/src/dpe/` lists the searched fields (checked); none to update
- [x] One commit `feat(dpe): …` with a body for a later agent, this plan included; `just commit-lint` passes

End-to-end and browser checks (`eng:test-browser`, design and accessibility reviewers) are deferred
to the final review: the markup does not change.

## Acceptance Criteria

- [x] Searching a project's alternative name, in any language it is stored in, finds the project
- [x] "reisbuchlein" finds "Reisbüchlein"; "éditer" finds "editer" and "editer" finds "éditer"
- [x] Existing searches (name, short description, shortcode, status, case-insensitivity) still work
- [x] Projects without alternative names behave as before
- [x] The new unit tests pass under `just test`

## Dependencies & Risks

- `unicode-normalization` is already in the lock file via `cpe-store-build`; adding it to
  `dpe_web` should need no repin. If Bazel asks for one, run the repin and include the lock change.
- Letters without a canonical decomposition (ß, ø, æ) are not folded to ASCII: "strasse" does not
  find "Straße". Accepted; documented in the `fold` doc comment.

## Success Metrics

The new tests and the existing `search_*` tests in `projects.rs` pass.

## References

- `areas/access/dpe/web/src/domain/projects.rs:74` (`filter_and_paginate`)
- `areas/access/cpe/store-build/src/generic/slug.rs:13` (existing NFKD + `is_combining_mark` fold)
- `shared/metadata/src/utils.rs:16` (`Multilingual`)
- `MODULE.bazel:315` (`unicode-normalization` crate spec)
