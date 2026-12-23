---
title: "feat: publish a project without its non-public items"
type: feat
date: 2026-12-23
author: "Balduin Landolt"
status: draft
linear: DEV-7990
prd: ../2026-11-19-vre-bridge/01-vre-bridge-PRD.md
---

# Publish a project without its non-public items

## Why

The public guard refuses a whole project when one resource or value in it is not public, so a project with a few
restricted items cannot be synced at all.

## What is different afterwards

Such a project is published without those items, much as an anonymous visitor sees it in the VRE. The bridge's page and
log say how many items were left out. Readers in the Access Area get no hint.

Out of scope: real access rights and restricted projects (DEV-7995), a hint for readers, the nightly order, the display
of a failed Sunday export.

## Decided by Balduin (2026-12-23)

- Left out: every resource and value the anonymous user cannot fully see. A still image with restricted view stays
  published as restricted view; restricted view on anything else counts as not fully visible.
- Missing or malformed permissions refuse the project, wherever they are in the selection.
- What is left is published, however little. A project with nothing public is taken offline: its state is "empty", which
  is neither a refusal nor an error. It comes back by itself once something is public again.
- A non-public file that a DaTEI file mapping needs refuses the project.
- Links and relations to a left-out resource are left out as those to a deleted one are.
- A link in formatted text to a left-out item is removed, its text stays. Nothing else in text is searched: an id or an
  address in running text may remain, and never refuses a project.
- What makes no sense without a left-out item is left out too. No dependent item refuses the project or leaks.
- The count is on the bridge's page and in the log, survives a restart, stays right after `unchanged`, and never
  reaches readers. No IRI of a left-out item on the page.

## Approach

`select` stays the one selection. The guard judges every selected subject: passed (with rights), left out, or a
violation. Any violation refuses, as today. The left-out set is closed over dependents, and a **filtered** `Selection`
is made from it. Everything after that (links, resources, values, representations, `SelectedFiles`) reads the filtered
selection alone, and `Rights` holds the passed subjects of the filtered selection alone. Every write of a resource, value
or representation asks `Rights`, values too, so writing any other subject is `LiftError::Internal`. The filtered selection
knows a left-out value as such (a `Dropped` reason of its own), so meeting one is no internal error.

A left-out resource takes its values, links and representation with it. For the rest of the lift a left-out subject
behaves as a deleted one: not checked against the closed list, a link to it dropped. A direct triple whose only live
LinkValue is left out is dropped, not `missing-link-value`.

| Depends on a left-out item | Result |
|---|---|
| Link, relation or membership to a left-out resource | dropped |
| Link whose LinkValue is left out | dropped |
| Part (`kb:isPartOf` and below) that loses a whole to a left-out item and has no whole left | left out too |
| Annotation (Region, LinkObj) that loses a target to a left-out item and has no target left | left out too, also when its other targets are deleted |
| Region that loses its geometry and has none left | left out too |
| Part or annotation with another whole or target left | stays, with that one |
| Annotation without a target, none of them lost to a left-out item | refuses as today (`missing-annotation-target`) |
| Region whose comment or colour is left out | stays without it; without a comment `oa:highlighting` |
| Resource whose file value is left out | stays without representation; a file mapping naming it refuses |
| Resource whose seqnum value is left out | stays without `dao:seqnum` |
| URI value that names a left-out item | dropped, as a link |

"Left out too" is repeated until nothing changes: a region on a page of a left-out book goes as well.

**Links in text.** In `dao:valueHasXml` an `<a>` whose `href` is a left-out item's IRI or ARK URL is unwrapped, its content
stays; another attribute that is such a link is removed. XML without one stays byte for byte the same, and XML that cannot be
parsed is published as it is. Plain text, labels and files are not searched.

**The count.** `Lifted::left_out` holds two numbers: resources left out, dependents included, and values left out of
published resources, file, seqnum and link values that are not public themselves included. A left-out resource's own
values are not counted, nor is a link dropped for its target. It goes through the refresh
report into the `refresh ended` line (`left_out_resources`, `left_out_values`) of each refresh that took an export and ended
`refreshed`, `unchanged` or `empty`, and into the history's SQLite file: a table with one row per project (project, generation, two numbers), migration `0003`,
upserted by each `refreshed` and each `unchanged` that compared an export, deleted with a withdrawal, never pruned. The
page shows it in a column "Left out" when the row's generation is the one online: "None", "2 resources, 5 values", or
"Not known" without a history or a matching row.

**Versions.** `TRANSFORMATION_VERSION` rises to 3 with a new pinned case. `INTERIM_FORMAT_VERSION` stays 1: the output
is a valid version 1 snapshot with fewer items, in the same terms with the same meaning.

**Nothing public** means that at least one resource was left out and none remains. The refresh withdraws both Ready tokens,
`sync` first, and ends as `empty`. A record beside the lock file holds what a token would say (T, server, versions, inputs
digest) and the two numbers, so neither a start nor a night without changes causes an export, and the page can show the state
without a history. Tokens win over a record; a lost record costs one export. The record never lies in `sync` or `media`.
Missing or malformed permissions still refuse and leave the old data online. A project without any resource lifts as
today.

**CPE's own requirements stay CPE's.** CPE refuses to build a project that lacks what its configuration requires (0803:
a page's seqnum and image, a region's colour, a resource its `curation.csv` names). It then keeps serving what it served,
and holds back the other projects' updates; after a restart the project answers 503. The bridge cannot know this and
reports the project as refreshed. `operations.md` says so, with what to do; a change in CPE is a follow-up.

## Decisions made during the work, seen and kept by Balduin

| Decision | Alternative | Reason |
|---|---|---|
| A part of a left-out whole is left out | keep it without its whole, as an anonymous visitor could still open it | a page without its book makes no sense to a reader, and CPE refuses the whole project over one |
| A region without its geometry is left out | keep it | it marks nothing, and CPE refuses the project over one |
| The count lives in the history file | Ready token; a file beside the lock | the token is in the Access Area's mount; the history survives restarts and the operator's process writes it too |
| Two numbers, dependents counted, links not | one number | "1 resource" and "1 value" differ much in weight |

## Done when

1. A project with a left-out resource and value of each kind is published; nothing of them is in the snapshot, the file
   manifest or the log. One general test takes every IRI, id, literal and file name of the left-out subjects from the
   fixture's quads by itself and looks for each in all three, so a new case is covered by adding quads. The fixture's
   left-out literals are distinctive; what is looked for excludes only what a published subject has too (classes,
   booleans, permissions), computed, not listed.
2. That test fails when the filter is bypassed for one kind (tried by hand).
3. Each row of the table above has a test.
4. Missing or malformed permissions on one item among left-out ones refuse, and list only the unreadable ones.
5. Nothing public takes the project offline as `empty`; it causes no export while nothing changes, survives a restart, and ends
   by itself when something is public again.
6. A DaTEI mapping on a left-out resource or file refuses.
7. A project with everything public gives the same bytes as before; the existing pinned cases do not change.
8. The page shows the count after a refresh, after a restart, after `unchanged` of both kinds and after an operator's
   refresh; a count of another generation is never shown.
9. A running `deposit-server` against a simulated DSP-API shows it.

## Steps

1. Lift: guard, filter, dependents, links in text, count, versions, pinned case, `FORMAT.md`.
2. The state "empty", report, log, history table, page. Needs 1.
3. ADR-0005, `CONTEXT.md`, `operations.md`; the text for the bridge's `CLAUDE.md` is proposed to Balduin. The last also says how soon a permission change reaches readers:
   DSP-API sets the resource's `lastModificationDate` when permissions of a resource, value or link change, so the next
   nightly run takes it. Not seen before Sunday: a change that bypasses the API, or one with a
   `newModificationDate` set in the past. A refused or failed refresh leaves the old data online, a now non-public item
   included. CPE keeping its previous build is the same case.

One PR, stacked on #755: this plan, and one commit with the change and its documentation.
