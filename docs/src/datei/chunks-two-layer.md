# Chunk order and labels: two layers

How chunk order and chunk labels flow through the engine. A change to the
chunks pipeline must keep the rules below. The Rebuild applies the preset: it
repopulates Layer B for every view.

## The model

Two layers, in a strict one-way flow. Layer A is a preset; Layer B is what
runs.

Layer B holds one row per **chunk** of a `file_based` view — produced by
its per-file split rules or by its container definition. A view with no
chunking has one unit spanning every file, which a chunk row cannot name
(`route_map.root_node_id` is a single node in a single file), so it has no
Layer B; a `file_driven` view's windows carry the driving file's own order
and labels. See [`display-units.md`](display-units.md).

```
   ┌─────────────────────────────────────────────────────────────────┐
   │  Layer A: PRESET (sort keys + label generator)                  │
   │  - Stored in `view_config`:                                     │
   │      `view.chunk_sort_preset` (JSON-at-leaf ChunkSortPreset)    │
   │      `view.label_generator`   (JSON-at-leaf LabelGenerator)     │
   │  - Read only when chunk rows are written. Never at render time. │
   └─────────────────────────────────────────────────────────────────┘
                                  │
                    one-way write │  (additive on a route_map build;
                                  │   destructive on repopulation)
                                  ▼
   ┌─────────────────────────────────────────────────────────────────┐
   │  Layer B: PERSISTED CHUNK STATE (what readers see)              │
   │  - `chunk_orders (view_id, root_node_id, order_index)`          │
   │  - `chunk_labels (view_id, root_node_id, label)`                │
   │  - No provenance flag. Rows are just rows.                      │
   │  - Read by every render, menu, unit list and cross-view path.   │
   └─────────────────────────────────────────────────────────────────┘
                                  │
                                  ▼
                       render / menu / unit navigation
                       (reads Layer B only)
```

Rule in one line: **Layer B is what runs; Layer A is a preset that overwrites
Layer B on demand.**

## The writers into Layer B

### Materialisation — additive, after a `route_map` build

`materialise_chunk_labels_in_conn` and `materialise_chunk_orders_in_conn`
(`areas/access/datei/store-build/src/ir/materialise.rs`), chained after
every route-map build by `pipeline::rebuild_view_derived_in_conn`
(`areas/access/datei/store-build/src/pipeline.rs`).

- Writes one row per chunk root that has none. Rows that already exist are
  never touched.
- New orders take `order_index` values from `MAX(order_index) + 1` for the
  view (tail-append); the sort preset orders the new rows among
  themselves, and existing rows never move.
- Prunes rows whose `root_node_id` is no longer a chunk root.

**Invariant:** after materialisation, every `root_node_id` in `route_map`
has exactly one row in each Layer B table.

The Rebuild builds a read model from empty, so here materialisation writes
every row from the preset; the tail-append and the pruning apply only to
rows that already exist.

A label part or sort key that targets an ancestor reads the element
ancestors, nearest first, of the node the unit opens at: the split element, the file's first boundary for the unit that merges
the preamble, the container node of a container view. A unit that holds no
boundary (a preamble unit of its own, a file without boundaries, a `none`
view's unit) reads ancestors from no node, so its ancestor parts are empty.

Element text read by the label generator and the sort preset follows the
view's whitespace rules (`whitespace.rules`); see
[`milestones.md`](milestones.md) §4a.

### The configuration's chunk state — after the derived rebuild

A relabel or a reorder is an edit no preset reproduces, so the
configuration document carries every chunk's label and order (`chunks`, a
`ChunkDoc` per chunk, keyed by its file's `original_path` and its root
node's durable id). The Rebuild's third step writes them back after the
derived rebuild (`pipeline::reapply_chunk_state`), so what the operator
left wins over what the preset generated. An entry whose root is no chunk
of the view any more is dropped and counted. The view's order is then
renumbered densely — chunks the document did not name keep their place
relative to the others, by their generated order and then their position
in the route map — and the relocation table, which mirrors the order, is
rebuilt.

### Repopulation — destructive

`pipeline::repopulate_layer_b`, inside one `LifecycleTx`:

1. `chunk_orders::wipe_for_view` and `chunk_labels::wipe_for_view`.
2. Evaluate the sort preset and label generator against the current
   `route_map` and write one row per chunk root.

Every edited order and label is overwritten. The Rebuild calls it for every
view (`rebuild_project_derived_with`), then `reapply_chunk_state_with`
restores the configured labels and order (both in
`areas/access/datei/store-build/src/pipeline.rs`; the Rebuild calls them
in `areas/access/datei/store-build/src/rebuild.rs`).

## The invariant that lets readers ignore Layer A

A chunk reader never consults `chunk_sort_preset` or `LabelGenerator`: it
reads the persisted label (`read_chunk_labels`,
`areas/access/datei/store/src/ir/route.rs`). Neither token appears in the
render layer: `areas/access/datei/web/src/viewer/render_chunk.rs`,
`areas/access/datei/store/src/ir/cross_view.rs` and
`areas/access/datei/store/src/viewer/slot_render.rs`. The persist half,
`areas/access/datei/store/src/ir/chunk_label_persist.rs`, composes labels
from `LabelGenerator` and is the one place allowed to. This is the sibling
of the no-XML-at-render invariant
(`areas/access/datei/store/tests/ir_no_xml_at_render.rs`).
<!-- unverified: no test in this repository pins the preset-free render layer. -->

## Positions and identity

A chunk's position in a URL (`/chunk/{n}`) is positional into the
user-visible order (Layer B `order_index`), not a stable identity key:
reordering shifts it. The render path resolves that position **once** and
passes the resolved `root_node_id` to everything downstream — the chunk
body, milestone stamping (`stamp_and_carry_in`) and slot resolution
(`resolve_slot_root`, `apply_ref_filters`) — so they cannot disagree about
which chunk is rendered. A durable id (`?at=`) is the stable address.

`route_map.chunk_idx` is a stable, load-derived identity key. It is used
for tail-append order under an empty preset and for the label generator's
fallback numbering (`"Chunk N"`, N = `chunk_idx + 1`).

`chunk_labels` has no `is_manual` column: rows carry no provenance flag. A
read model stamped with another `SCHEMA_VERSION` is refused, never
migrated.

## Tests

| Concern | Test file |
|---|---|
| Layer B is complete after every rebuild | `areas/access/datei/store-build/tests/layer_b_complete_after_rebuild.rs` |
| A reload preserves other files' rows (materialisation is additive) | `areas/access/datei/store-build/tests/reload_preserves_other_files.rs` |
| Repopulation wipes and rewrites | `areas/access/datei/store-build/tests/repopulate_wipes_and_rewrites.rs` |
| The configuration's chunk state is written back | `areas/access/datei/store-build/tests/chunk_state_restore.rs` |
