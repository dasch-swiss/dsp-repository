# Where a view's units come from

A view's **display-unit kind** says where its units come from, and is
chosen once, at creation: `file_based` takes them from the bound files,
`file_driven` from a loaded driving file. A `file_based` view also has a
**chunking**, chosen once alongside the kind, which says how the files
are divided. See `view_config`
(`areas/access/datei/core/src/ir/view_config.rs` and
`areas/access/datei/store/src/ir/view_config.rs`): `DisplayUnitKind`,
`Chunking`, `UnitModel`.

| Kind | Chunking | Units | Unit model |
|---|---|---|---|
| `file_based` | `split` | each file divided by its own split rule | `Chunks` |
| `file_based` | `container` | one chunk per node matching the container definition, in every file | `Chunks` |
| `file_based` | `none` | one unit over every bound file | `Whole` |
| `file_driven` | — | the windows the driving file declares | `DrivenWindows` |

The kind is `view.display_unit_kind`, the chunking `view.chunking`, both
in `view_config` and both written by every `views` insert
(`write_new_view_defaults_in_conn`); applying the configuration
overwrites them. Read them through `resolve_display_unit_kind`, `resolve_chunking`
and `resolve_unit_model`, never the raw keys. An unknown kind, or a
`file_based` view whose chunking is absent or unknown, fails to resolve
— nothing guesses a pipeline for it.

A `file_driven` view derives nothing: its windows are declared by a
loaded **driving file**, a TEI artefact a project generates with its own
scripts. The file states which nodes align across sources and which
stand alone, in what order, under what labels — a structure to assemble.
Parallel witnesses are the shape that names most of the vocabulary
here, but the mechanism is the general
one: any set of nodes, gathered into a fixed grid and painted by bands.

## Split

Each bound file has its own split rule (`split_config.{source_file_id}.*`):
the whole file, or divided at an element. The chunks of a file tile it —
every node lands in exactly one — so a split element must not nest
within itself. DaTEI does not check this; a nesting split element gives
wrong units.

## Container

One definition for the whole view: an element plus attribute predicates
on the node itself, e.g. `div[@type="chapter"]`, in `view_config` under
`container.element` / `container.filter_json`. Read it through
`container::resolve_container_def`. It matches at any depth, in every
bound file, and each match is one chunk: exactly that node's subtree.

The chunks do not tile. What lies between matches, before the first and
after the last — a book's heading, a `<front>`, a `<back>` — belongs to
no chunk, and a match inside another match is a chunk of its own, so
the non-nesting rule for splits does not apply. A node inside
overlapping chunks resolves to the first in display order. Chunks
follow bind order, then document order; a file with no match
contributes none.

A container view with no definition yet has no chunks.

Everything keyed on a chunk works on container chunks unchanged:
labels and order in Layer B, tables restricted to the chunk, text
slots, milestone carry-in, `?at=`.

## None

One unit over every bound file, at position 0, labelled with the
view's own label. It is no single node, so it has no `route_map` row
and no Layer B. A text slot prints its picked element's first match in
the whole view, in bind order then document order, once; a table reads
its own scope. Milestone carry-in follows document order per file.
`?at=` naming a node of a bound file answers position 0.

## Storage

- **Kind, chunking and container definition** — `view_config`, written
  from the configuration document's view entries.
- **Chunks** — `route_map`, derived from the kind, the chunking and the
  split rules or the container.
- **Chunk labels and order** — Layer B (`chunk_labels`, `chunk_orders`;
  see [`chunks-two-layer.md`](chunks-two-layer.md)). Derived tables,
  but a relabel or reorder is an edit no preset reproduces, so the
  configuration document carries every chunk's label and order and the
  Rebuild writes them back.
- **Driven windows** — `driven_window` and the other `driven_*` tables,
  loaded from the driving file in the Rebuild's fourth step.

## Routing

Every unit model is served by the one reader route:

- `GET {base}/{shortcode}/{view}/chunk/{n}`. `n` is a position in the
  view's display order, which the render entry resolves against the
  view's unit model — `route_map` in Layer B order for chunks, position
  0 for the whole view, `driven_window` for a driven view.
  Out-of-range → 404. `?at=` resolves to the chunk holding the node, to
  0 in a view with no chunking, and to the lowest window holding the
  node in a driven view; a node no unit holds keeps the requested
  position. `?w=` beats `?at=`. A table's `unit_link` value part
  resolves through `?at=` like a citation.

  A window of a `file_driven` view holds a node whose start tag lies in
  the subtree of a node one of its cells (`<link>` or `<ptr>`) resolves
  to; an unresolved cell holds nothing. A node may be held by several
  windows or by none. Holding says nothing about what the window paints.

  In a chunked view "holding" depends on the chunking. In a `split` view
  a node is held by every chunk it is *present* in — a chunk in which one
  of its leaves (a text run or an empty element, `subtree_end =
  doc_order`) lies — and resolves to the lowest display position among
  them; an element whose
  start tag precedes a cut while its content follows it is therefore
  held by the later chunk. In a `container` view a node is held by the
  chunks enclosing its start tag. Either way the lowest display position
  wins, and a relocation slot's chunk joins the candidates
  (`cross_view::unit_positions_for_nodes` and `presence`, in
  `areas/access/datei/store/src/ir/`).

The preview addresses units by the same positions.

A `file_driven` window is also addressable by the `<linkGrp xml:id>`
the driving file declares, through
`driven_grid_read::window_position` (`areas/access/datei/store/src/ir/driven_grid_read.rs`). A
position shifts whenever a regenerated file inserts a window before
it; the declared id does not, so it is what a citation holds onto.
Both that resolver and `read_window` order by `(window_idx,
window_id)` — the same tuple, so an id always resolves to the position
that renders it. Windows without resolved cells count in that order.

## What a driving file may declare about an alignment

A `<linkGrp>` holds two things, and they are different assertions:

- A **`<link>`** says N nodes *correspond*. Its `@target` entries are
  positional, 1:1 with the window's `@domains`, which is the format's
  one contract and what the loader checks.
- A **`<ptr>`** *assembles* one node into the window. It corresponds to
  nothing — a shared header, a common note, a piece of metadata
  standing for every column at once — so it is not positional and has
  no arity to check. Its one cell enters at the first column and
  asserts nothing about that column.

`driven_alignment.kind` records which of the two declared each alignment,
and a band guard selects on it as `alignment.kind`.

Either may carry `@type` to say what kind of thing it declared — a
header, a verse, a marginalia-to-print comparison.

**DaTEI defines no types and enforces none.** The driving file is a
produced blueprint, generated by a project's own scripts; naming what
it built is the generator's job, not something to infer by inspecting
the nodes it points at. The contract is one sentence: *if you want
different alignments handled differently, declare different types.*

An untyped file is not deficient — `driven_alignment.type` is NULL for
those, and the driving-file report (`ir::driving_file_report`) lists them
apart from the typed ones, so a file that types some and not others shows the gap. `kind` is bound whatever
the file says, so a guard reaches an untyped alignment that `type`
cannot.

Both live on `driven_alignment`, one entry per declared alignment, rather
than on `driven_cell`: they describe the alignment, not each target, and
repeating either per column would let four copies of one fact
disagree.

## Placing a driven view's grid

A `file_driven` view's cells reach the reading page the same way every
other kind's do: through a page-setup slot. The kind is `FileDriven` (`file_driven`), and
`page_setup::ensure_kind_fits_view` admits it only for this view kind
— a window is the one thing it can paint, and no other kind has one.

The slot carries no picker and no table id. What it renders is
decided entirely by the loaded artefact plus the view's band
definitions.

## How a driven view paints

A **band definition** is a rule: a guard that decides which
alignments it paints, plus what each column of those alignments
emits. Definitions live in `driven_band_defs` / `driven_band_cells`, one
grid per view.

Several definitions may fire on one alignment, in definition order —
a label band above a text band is two definitions guarded the same
way. An alignment matching none paints nothing.

A band always emits **every** column of the window; a cell
whose own condition fails emits an empty one. So "print this header
once across the width" is not a layout mode but a guard plus CSS.

The decision belongs upstream, in the artefact. A project that wants
one header printed declares a `<ptr>` at it — one node, assembled into
the window — and guards a band on `alignment.kind == "ptr"`, or on
`kind` and `type` together when the file types its pointers. The band
paints that node in its first column and leaves the rest empty. That
column is one witness's, so a reader who hides the witness hides the
header; the `<ptr>` belongs in a column readers do not hide. Two
rules in the view's edited CSS stretch it across the width:
`.datei-driven-band-{token} { grid-column: 1 / -1; }` spans the filled cell, and
`.datei-driven-band-{token}:empty { display: none; }` takes the band's empty
cells out of the other columns, which would otherwise claim the grid
line the spanning cell already fills.

Reaching the same result from configuration alone is possible — one
band definition per witness, each guarded to fire only when its column
is the one to show — but that spreads across the bands a fact the
driving file can state once.

A view with no saved definitions paints
`driven_grid::default_grid` (`areas/access/datei/core/src/ir/driven_grid.rs`): one band,
guard `true`, every column rendering its node. Deleting every band
returns to it.

## A driven view's readability

`driving_file_resolve::grid_health` separates three states a unit
count cannot: no driving file loaded, a file that declared no windows,
and windows whose cells resolve to nothing. Only the first two are
legitimately empty.

The third is a fault, and the project page (`{base}/{shortcode}`, when the
project has no landing TOC) lists the view with the fault rather than
skipping it (`view_units` in `areas/access/datei/server/src/serve.rs`): a view that vanishes reads as deliberately
unpublished, which sends an operator hunting for which view broke
instead of showing them. A cell counts as readable only when it
reached a node — a declared absence is a resolution, but it paints
nothing, so a grid of nothing but absences has nothing to read.

## Module separation

The kind, the chunking and the unit model are resolved in
`areas/access/datei/store/src/ir/view_config.rs`, the container definition
and its node matcher in `areas/access/datei/core/src/ir/container.rs` and
`areas/access/datei/store/src/ir/container.rs`, and a driven view's windows
are read in `areas/access/datei/store/src/ir/driven_grid_read.rs`.
