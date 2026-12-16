//! Schema DDL for the IR SQLite database.
//!
//! The schema is hand-rolled. `init_schema` runs a single `execute_batch`
//! of `SCHEMA_DDL` against a fresh (or already-initialised) connection.
//! All DDL uses `CREATE TABLE IF NOT EXISTS` / `CREATE INDEX IF NOT
//! EXISTS` so re-opening an existing DB is a no-op.
//!
//! A DB on disk stamped with another `SCHEMA_VERSION` is refused by
//! [`ensure_schema_version`]; the operator rebuilds it.

use std::path::Path;

use rusqlite::Connection;

use super::error::IrError;

/// Canonical schema version stamped into the DB via `PRAGMA user_version`
/// at the end of every successful `init_schema` run.
///
/// The version is a single monotonic integer so:
///
/// - `IrDb::schema_version()` can be asserted in tests as the acceptance gate for a schema bump.
/// - A file of another version is detected in one cheap PRAGMA read and refused by
///   [`ensure_schema_version`].
pub const SCHEMA_VERSION: u32 = 71;

/// Refuse a database whose `PRAGMA user_version` (`on_disk`) is not
/// [`SCHEMA_VERSION`]. The single place a version comparison is made.
pub fn ensure_schema_version(path: &Path, on_disk: i64) -> Result<(), IrError> {
    if on_disk == i64::from(SCHEMA_VERSION) {
        return Ok(());
    }
    Err(IrError::SchemaVersionMismatch {
        path: path.to_path_buf(),
        found: on_disk,
        expected: SCHEMA_VERSION,
    })
}

/// PRAGMAs set on every `IrDb::open`.
/// `journal_mode=WAL` and `foreign_keys=ON` need to be set per-connection.
///
/// `busy_timeout = 5000` lets readers wait up to 5 s for the writer to
/// release the WAL lock instead of failing immediately with `SQLITE_BUSY`.
/// `mmap_size` lets SQLite read pages straight from the page cache
/// instead of copying them through its own buffer, which is worth
/// ~16% on a mixed read pass over a multi-GB IR. `cache_size` stays at
/// 64 MiB: raising it to 256 MiB measured flat on the same corpus, so
/// the memory buys nothing.
pub const CONNECTION_PRAGMAS: &str = "
    PRAGMA foreign_keys = ON;
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = NORMAL;
    PRAGMA temp_store = MEMORY;
    PRAGMA cache_size = -65536;
    PRAGMA mmap_size = 1073741824;
    PRAGMA busy_timeout = 5000;
";

/// Single hand-written DDL batch — the canonical IR schema.
///
/// A consistent set of `CREATE TABLE IF NOT EXISTS` / `CREATE INDEX IF NOT
/// EXISTS` statements, run unconditionally on every `IrDb::open`.
const SCHEMA_DDL: &str = r##"
    CREATE TABLE IF NOT EXISTS project_meta (
        key   TEXT PRIMARY KEY,
        value TEXT
    ) WITHOUT ROWID;

    -- Seed the meta rows the runtime expects. Idempotent: ON CONFLICT
    -- DO NOTHING leaves the existing values untouched on re-open.
    --
    -- pointer_config default is a positive list over the four attributes
    -- the page-setup slot model's `keep_only_*` ref flags rely on
    -- (`target`, `ref`, `from`, `to`). Narrower than `PointerConfig::All`
    -- on purpose.
    INSERT INTO project_meta(key, value) VALUES
        ('pointer_config_json',
         '{"mode":"positive_list","attributes":["target","ref","from","to"]}')
        ON CONFLICT(key) DO NOTHING;
    -- The default whitespace configuration honours `xml:space`.
    INSERT INTO project_meta(key, value) VALUES
        ('whitespace_config_json', '{"honour_xml_space":true}')
        ON CONFLICT(key) DO NOTHING;
    INSERT INTO project_meta(key, value) VALUES
        ('created_at', strftime('%Y-%m-%dT%H:%M:%fZ','now'))
        ON CONFLICT(key) DO NOTHING;

    -- ----- Views ---------------------------------------------------
    -- `name` is an opaque internal id-string (e.g. `view-{rowid}`);
    -- `label` is the human-visible display text.
    CREATE TABLE IF NOT EXISTS views (
        id               INTEGER PRIMARY KEY,
        name             TEXT    NOT NULL,
        label            TEXT    NOT NULL DEFAULT '',
        cache_generation INTEGER NOT NULL DEFAULT 0
    );
    -- A view's `name` is the slug it is addressed by and must be
    -- unique within a project.
    CREATE UNIQUE INDEX IF NOT EXISTS views_name_uniq ON views(name);

    -- ----- View ↔ source file bindings ----------------------------
    -- view_id → views.id is CASCADE: file bindings are owned by the view.
    -- source_file_id → source_files.id is RESTRICT: a bound source file
    -- must not be removed out from under a live view.
    CREATE TABLE IF NOT EXISTS view_files (
        view_id        INTEGER NOT NULL
            REFERENCES views(id) ON DELETE CASCADE,
        source_file_id INTEGER NOT NULL
            REFERENCES source_files(id) ON DELETE RESTRICT,
        kind           TEXT    NOT NULL
            CHECK (kind IN ('tei', 'odd', 'css')),
        sort_index     INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (view_id, source_file_id, kind)
    ) STRICT;

    CREATE INDEX IF NOT EXISTS idx_view_files_by_view
        ON view_files(view_id, kind, sort_index);

    -- ----- View config KV bag -------------------------------------
    -- Typed KV bag. CASCADE: KV rows are owned by the view.
    CREATE TABLE IF NOT EXISTS view_config (
        view_id INTEGER NOT NULL
            REFERENCES views(id) ON DELETE CASCADE,
        key     TEXT    NOT NULL,
        value   TEXT    NOT NULL,
        PRIMARY KEY (view_id, key)
    ) STRICT;

    -- ----- View edited styles -------------------------------------
    -- One row per CSS variant card on the Elements tab. This is
    -- **Layer 2 (Edited CSS)** of the three-layer separation — the
    -- editable copy of extracted CSS. The composer reads these rows
    -- ordered by (element, order_idx) and emits them in the applied
    -- stylesheet. CASCADE so variants disappear when the view is
    -- deleted. See `areas/access/datei/CONTEXT.md` (*Extracted, Edited and Applied CSS*).
    --
    -- Each variant row carries two independent fields:
    --   * `css_body` — may be empty. When non-empty, the composer
    --     emits it into Layer 3.
    --   * `label_generator` — optional JSON blob storing a
    --     `LabelGenerator` struct. When present, the DOM emitter
    --     evaluates the row's `selector` (bounded subset) to decide
    --     which nodes get a `RenderEvent::LabelInsert`, placed at the
    --     start or end of the matched element per the generator's
    --     `inject_at`.
    -- A single variant card can style an element AND inject a computed
    -- label onto matching nodes, or do only one of the two.
    CREATE TABLE IF NOT EXISTS view_edited_styles (
        id              INTEGER PRIMARY KEY AUTOINCREMENT,
        view_id         INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        element         TEXT    NOT NULL,
        selector        TEXT    NOT NULL,
        order_idx       INTEGER NOT NULL,
        css_body        TEXT    NOT NULL,
        label_generator TEXT
    );
    CREATE INDEX IF NOT EXISTS idx_view_edited_styles_view_element
        ON view_edited_styles(view_id, element, order_idx);

    -- ----- Source files -------------------------------------------
    --   * `original_path` is the full relative path under the upload
    --     root (e.g. `tei/letters/foo.xml`). UNIQUE.
    --   * `category` ('tei'|'odd'|'css') is a typed column; all bytes
    --     live mirrored under `files/`. The CHECK mirrors
    --     `view_files.kind` so the two stay in sync.
    CREATE TABLE IF NOT EXISTS source_files (
        id            INTEGER PRIMARY KEY,
        original_path TEXT    NOT NULL UNIQUE,
        storage_path  TEXT    NOT NULL,
        category      TEXT    NOT NULL CHECK (category IN ('tei','odd','css')),
        registered    INTEGER NOT NULL,
        loaded_at   TEXT,
        content_hash  TEXT,
        -- The whitespace configuration (`project_meta.whitespace_config_json`)
        -- this file was last loaded with; NULL until it is loaded.
        whitespace_config_json TEXT
    );
    CREATE INDEX IF NOT EXISTS idx_source_files_category
        ON source_files(category);

    -- ----- Nodes (TEI tree) ---------------------------------------
    CREATE TABLE IF NOT EXISTS nodes (
        id               INTEGER PRIMARY KEY,
        source_file_id   INTEGER NOT NULL REFERENCES source_files(id) ON DELETE CASCADE,
        parent_id        INTEGER REFERENCES nodes(id),
        ordinal          INTEGER NOT NULL,
        doc_order        INTEGER NOT NULL,
        subtree_end      INTEGER NOT NULL,
        kind             TEXT NOT NULL CHECK (kind IN ('element','text')),
        element_name     TEXT,
        xml_id           TEXT,
        xml_id_collision INTEGER NOT NULL DEFAULT 0,
        text_value       TEXT,
        depth            INTEGER NOT NULL DEFAULT 0,
        namespace        TEXT,
        -- Durable, citable identity for an element node. NULL for
        -- `kind='text'` (a text node carries no HTML `id`). Computed once
        -- at load by `crate::ir::durable_id` and never recomputed —
        -- consumers read this column, they do not derive it.
        durable_id       TEXT,
        -- The gap directly before this node in its parent, as load decided
        -- it (`ir::types::Gap`): 0 nothing, 1 a space, 2 a word boundary
        -- that prints nothing. `ir/load.rs` writes it by TEI's model, and
        -- `ir::spacing` rewrites the gaps a spacing override decides; rows
        -- created elsewhere carry 0.
        ws_before        INTEGER NOT NULL DEFAULT 0,
        -- The gap directly before this element's end tag, after its last
        -- child (same values and writer as ws_before).
        ws_trailing      INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS idx_nodes_element_name
        ON nodes(element_name);
    CREATE INDEX IF NOT EXISTS idx_nodes_xml_id
        ON nodes(xml_id);
    CREATE UNIQUE INDEX IF NOT EXISTS idx_nodes_parent_ord
        ON nodes(parent_id, ordinal);
    CREATE UNIQUE INDEX IF NOT EXISTS idx_nodes_xmlid_per_file
        ON nodes(source_file_id, xml_id) WHERE xml_id IS NOT NULL;
    -- Two indexes on `durable_id`, mirroring the `xml_id` pair above:
    -- the composite UNIQUE one enforces injectivity per file, while the
    -- plain one serves a lookup by `durable_id` alone (the `?at=` route
    -- arrives with nothing else, and SQLite cannot use a composite
    -- index's second column as a standalone key).
    CREATE UNIQUE INDEX IF NOT EXISTS idx_nodes_durable_id_per_file
        ON nodes(source_file_id, durable_id) WHERE durable_id IS NOT NULL;
    CREATE INDEX IF NOT EXISTS idx_nodes_durable_id
        ON nodes(durable_id) WHERE durable_id IS NOT NULL;
    CREATE INDEX IF NOT EXISTS idx_nodes_source_doc_order
        ON nodes(source_file_id, doc_order);
    -- Supports `source_file_has_element` (per-file existence probe used
    -- by `seed_per_file_split_defaults` at view / file bind time).
    -- Without this index the probe scans nodes for the source_file.
    CREATE INDEX IF NOT EXISTS idx_nodes_source_element_name
        ON nodes(source_file_id, element_name);
    -- Covers a file's elements of one name as `doc_order` ranges, in
    -- `doc_order` (the reader search's result-set entities), without a
    -- table lookup or a sort.
    CREATE INDEX IF NOT EXISTS idx_nodes_source_element_doc_order
        ON nodes(source_file_id, element_name, doc_order, subtree_end);
    -- Serves `file_root` / `file_root_full` (`route.rs`), the per-file
    -- root lookup `compute_chunks` runs once per source file.
    --
    -- Required for correct planning once `sqlite_stat1` exists: there is
    -- exactly one `parent_id IS NULL` row per file, so a statistics-armed
    -- planner treats that predicate as highly selective and seeks
    -- `idx_nodes_parent_ord` — which holds every file's root, so each
    -- lookup scans all of them. Making `source_file_id` the seek key is
    -- what keeps the lookup O(1) per file. This index and
    -- `ir::db::optimize` ship together; neither is correct alone.
    CREATE INDEX IF NOT EXISTS idx_nodes_file_root
        ON nodes(source_file_id) WHERE parent_id IS NULL;

    -- ----- Attributes ---------------------------------------------
    CREATE TABLE IF NOT EXISTS attributes (
        node_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
        name    TEXT NOT NULL,
        value   TEXT NOT NULL,
        PRIMARY KEY (node_id, name)
    ) WITHOUT ROWID;

    -- ----- Node marker classes ------------------------------------
    -- Per-node `datei-no-{attr}` marker classes stamped at load from
    -- the analyser's per-elementSpec `attrs_referenced` set. The
    -- conflict analyser drives which attributes are eligible per
    -- element; the load stage tests the source XML node for absence
    -- of each eligible attribute and writes one row per applicable
    -- marker.
    --
    -- CASCADE on `nodes`: reload performs `DELETE FROM nodes WHERE
    -- source_file_id = ?1` before re-inserting, which clears stale
    -- markers for the file in lock-step with the nodes themselves.
    -- WITHOUT ROWID with a `node_id`-leading PRIMARY KEY: the PK B-tree
    -- is itself the index for the renderer's bulk load (`SELECT
    -- class_name FROM node_marker_classes WHERE node_id IN (?,?,…)`,
    -- mirroring `fetch_attributes_bulk` and chunked at 900 ids), which
    -- reads rows in `(node_id, class_name)` order — exactly PK order, so
    -- no sort and no secondary index.
    CREATE TABLE IF NOT EXISTS node_marker_classes (
        node_id    INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
        class_name TEXT    NOT NULL,
        PRIMARY KEY (node_id, class_name)
    ) WITHOUT ROWID;

    -- ----- Pointer prefix defs ------------------------------------
    CREATE TABLE IF NOT EXISTS prefix_defs (
        source_file_id      INTEGER NOT NULL REFERENCES source_files(id) ON DELETE CASCADE,
        ident               TEXT NOT NULL,
        match_pattern       TEXT NOT NULL,
        replacement_pattern TEXT NOT NULL,
        PRIMARY KEY (source_file_id, ident)
    ) WITHOUT ROWID;

    -- ----- Reference edges ----------------------------------------
    --   * `resolved_by` records which stage of the two-stage cross-file
    --     pointer resolver bound this edge:
    --       'relative_to_source' — joined against the source file's
    --                              own directory (preferred match).
    --       'root_relative'      — fallback: joined against the project
    --                              upload root.
    --       NULL                 — internal/same-file edge (no
    --                              cross-file resolution performed) or
    --                              unresolved.
    --   * `alternate_target_node_id` records the second-stage candidate
    --     when both stages produced a hit; the diagnostics UI surfaces
    --     this as a "did you mean…?" hint.
    --   * `raw_target` is the verbatim pointer string from the source
    --     attribute (e.g. `letters.xml#foo`), preserved for the
    --     diagnostics panel even after the edge is resolved.
    CREATE TABLE IF NOT EXISTS ref_edges (
        source_node_id           INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
        attr_name                TEXT    NOT NULL,
        position                 INTEGER NOT NULL,
        target_node_id           INTEGER REFERENCES nodes(id) ON DELETE SET NULL,
        target_external_path     TEXT,
        target_unresolved        INTEGER NOT NULL,
        unresolved_reason        TEXT,
        resolved_by              TEXT    NULL,
        alternate_target_node_id INTEGER NULL REFERENCES nodes(id) ON DELETE SET NULL,
        raw_target               TEXT    NULL,
        PRIMARY KEY (source_node_id, attr_name, position)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS idx_ref_edges_target
        ON ref_edges(target_node_id);
    CREATE INDEX IF NOT EXISTS idx_ref_edges_attr
        ON ref_edges(attr_name);

    -- ----- Route map ----------------------------------------------
    -- The chunks of a `file_based` view. Keyed by (view_id, chunk_idx);
    -- `chunk_idx` is dense, monotonically increasing across the view's
    -- source files in `view_files.sort_index` order. `root_node_id` is a
    -- chunk's stable identity and is what the render path resolves
    -- against (see `route::list_route_map_ordered`).
    --
    -- Empty for a view with no chunking: its one unit spans every file,
    -- which one node id cannot name.
    -- `root_node_id` alone among this schema's `nodes` references does
    -- not CASCADE: chunk geometry must never be silently orphaned by a
    -- node disappearing. So whatever replaces a file's nodes drops the
    -- chunks rooted in them first — `load::load_in_conn_ex` per
    -- file (across every view binding it), the reload handler's
    -- `wipe_project_derived_data_in_conn` wholesale.
    CREATE TABLE IF NOT EXISTS route_map (
        view_id      INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        chunk_idx    INTEGER NOT NULL,
        root_node_id INTEGER NOT NULL REFERENCES nodes(id),
        doc_order_end INTEGER NOT NULL,
        PRIMARY KEY (view_id, chunk_idx)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS idx_route_map_root
        ON route_map(root_node_id);

    -- ----- Element section membership (derived) -------------------
    -- For each element name occurring in the view's bound TEI files,
    -- whether it appears under `<text>` and/or under `<teiHeader>`.
    -- A pure function of the bound files + `nodes`; recomputed by the
    -- derived-rebuild. `element_name` is the lowercased slug (the form
    -- the Elements-tab section filter keys on). CASCADEs off the view.
    CREATE TABLE IF NOT EXISTS element_section_membership (
        view_id      INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        element_name TEXT    NOT NULL,
        in_text      INTEGER NOT NULL,
        in_header    INTEGER NOT NULL,
        PRIMARY KEY (view_id, element_name)
    ) WITHOUT ROWID;

    -- ----- Slot relocation membership (derived) -------------------
    -- Which chunk(s) a node RENDERS in beyond its positional chunk,
    -- because a page-setup slot relocates it: either a ref-filtered
    -- slot (`keep_only_*`) pulls it in via a `ref_edges` edge, or an
    -- `ignore_chunk_boundaries` slot renders its whole picked subtree
    -- in every chunk. Positional (non-relocated) nodes are absent;
    -- resolvers union these rows with the positional result. A pure
    -- function of `nodes` + `ref_edges` + `page_setup_slots`; computed
    -- by `viewer::slot_render::rebuild_slot_relocation_membership_in_conn`
    -- (reusing the render-time `viewer::slot_render::apply_ref_filters`).
    -- `chunk_index` is `chunk_orders.order_index`. CASCADEs off the
    -- view. No secondary index: the two read paths both filter on a
    -- `(view_id, node_id)` prefix of the PK, which the WITHOUT ROWID
    -- clustered key already serves.
    CREATE TABLE IF NOT EXISTS slot_relocation_membership (
        view_id     INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        node_id     INTEGER NOT NULL,
        chunk_index INTEGER NOT NULL,
        PRIMARY KEY (view_id, node_id, chunk_index)
    ) WITHOUT ROWID;

    -- ----- Chunk labels (Layer B) --------------------------------
    -- Persisted per-chunk labels, keyed by the chunk's STABLE
    -- identity (`root_node_id`). Rows are just rows: there is no
    -- provenance flag distinguishing generated from manual. The
    -- sort preset + label generator (Layer A) populate this table
    -- on demand via repopulation, which wipes and rewrites the
    -- view's rows in one transaction; a Chunks-tab edit and a bulk
    -- import call `chunk_labels::upsert_label` directly.
    --
    -- CASCADE on both FKs: dropping a view, or reloading a
    -- source file (which deletes+reinserts its `nodes`), clears
    -- the affected rows in lock-step. Materialisation then
    -- rewrites them from the current generator.
    CREATE TABLE IF NOT EXISTS chunk_labels (
        view_id      INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        root_node_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
        label        TEXT    NOT NULL,
        PRIMARY KEY (view_id, root_node_id)
    ) WITHOUT ROWID;

    -- ----- Chunk orders (Layer B) --------------------------------
    -- Persisted per-chunk order. Sole runtime source of truth for
    -- user-visible chunk ordering: render, menu, paginator, and
    -- cross-view code order by `order_index` (NOT
    -- `route_map.chunk_idx`, which is a stable identity key for
    -- permalinks only).
    --
    -- Mirrors `chunk_labels` in shape and CASCADE semantics.
    -- `order_index` is a dense permutation of `[0..N-1]` for the
    -- view's `N` chunks. Materialisation preserves this invariant
    -- by tail-appending new rows at `MAX(order_index) + 1`.
    CREATE TABLE IF NOT EXISTS chunk_orders (
        view_id      INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        root_node_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
        order_index  INTEGER NOT NULL,
        PRIMARY KEY (view_id, root_node_id)
    ) WITHOUT ROWID;
    -- A unit's images find its chunk by display position
    -- (`ir::image_query::unit_ranges`).
    CREATE INDEX IF NOT EXISTS idx_chunk_orders_order
        ON chunk_orders(view_id, order_index);

    -- ----- Pending pointers ---------------------------------------
    CREATE TABLE IF NOT EXISTS pending_pointers (
        source_node_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
        source_file_id INTEGER NOT NULL REFERENCES source_files(id) ON DELETE CASCADE,
        attr_name      TEXT NOT NULL,
        position       INTEGER NOT NULL,
        raw_token      TEXT NOT NULL,
        PRIMARY KEY (source_node_id, attr_name, position)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS idx_pending_pointers_source_file
        ON pending_pointers(source_file_id);

    -- ----- Page-setup grid ----------------------------------------
    -- Presence marker only. One row per view means "this view has a
    -- page setup". The composer conditions grid-block emission on
    -- get_grid() returning Some/None. Grid name is hardcoded to
    -- 'main' at composer/render time; layout is a flat 12-column
    -- subgrid, so rows/cols/tracks are not stored.
    CREATE TABLE IF NOT EXISTS page_setup_grids (
        view_id INTEGER PRIMARY KEY REFERENCES views(id) ON DELETE CASCADE
    ) STRICT;

    -- ----- DaTEI Table definitions ---------------------------------
    -- Configuration state for the rule-based painter (DaTEI Table): a
    -- table is a declarative template — scope + ordered rows of rules,
    -- each row an ordered set of cells. The `dt_tables` row is the
    -- stable identity slots reference; rows and cells are replaced
    -- wholesale when a definition is saved (the save unit is the whole
    -- definition, `src/ir/dt_tables.rs`).
    --
    -- Table and row names are their own CSS class tokens (the suffix in
    -- `datei-table-{name}` / `datei-table-row-{name}`); `ir::page_setup::validate_name`
    -- is the one rule. Expression columns hold raw text (conditions) or JSON
    -- blobs (filters, value parts, styles), validated at save time and
    -- evaluated at render time. `file_ids_json` is a tagged JSON blob for
    -- the table's data-source file set: NULL = none (no files),
    -- {"kind":"all"} = every bound TEI file, {"kind":"ids","ids":[…]} = a
    -- subset. See `ir::dt_file_selection`.
    CREATE TABLE IF NOT EXISTS dt_tables (
        id                        INTEGER PRIMARY KEY AUTOINCREMENT,
        view_id                   INTEGER NOT NULL
            REFERENCES views(id) ON DELETE CASCADE,
        name                      TEXT    NOT NULL,
        containment_path          TEXT    NULL,
        file_ids_json             TEXT    NULL,
        restrict_to_current_chunk INTEGER NOT NULL DEFAULT 1,
        condition                 TEXT    NOT NULL DEFAULT 'true',
        style_json                TEXT    NULL
    ) STRICT;
    CREATE UNIQUE INDEX IF NOT EXISTS dt_tables_view_name_uniq
        ON dt_tables(view_id, name);

    CREATE TABLE IF NOT EXISTS dt_rows (
        id             INTEGER PRIMARY KEY AUTOINCREMENT,
        table_id       INTEGER NOT NULL
            REFERENCES dt_tables(id) ON DELETE CASCADE,
        sort_index     INTEGER NOT NULL,
        name           TEXT    NOT NULL,
        picker_element TEXT    NOT NULL,
        filter_json    TEXT    NULL,
        condition      TEXT    NOT NULL DEFAULT 'true',
        style_json     TEXT    NULL,
        level          INTEGER NULL
    ) STRICT;
    CREATE UNIQUE INDEX IF NOT EXISTS dt_rows_table_name_uniq
        ON dt_rows(table_id, name);
    CREATE INDEX IF NOT EXISTS idx_dt_rows_table
        ON dt_rows(table_id, sort_index);

    CREATE TABLE IF NOT EXISTS dt_cells (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        row_id     INTEGER NOT NULL
            REFERENCES dt_rows(id) ON DELETE CASCADE,
        sort_index INTEGER NOT NULL,
        condition  TEXT    NOT NULL DEFAULT 'true',
        value_json TEXT    NULL,
        style_json TEXT    NULL
    ) STRICT;
    CREATE INDEX IF NOT EXISTS idx_dt_cells_row
        ON dt_cells(row_id, sort_index);

    -- ----- Driven-grid band definitions -----------------------------
    -- How a `file_driven` view paints the alignments a driving file
    -- declared. One grid per view, so the view row IS the grid — no
    -- parent table, unlike `dt_tables` where a view holds several.
    --
    -- A band definition is a RULE, not an output row: its `guard`
    -- decides which alignments it paints, and several definitions may
    -- fire on one alignment (a label band above a text band). An
    -- alignment that matches nothing paints nothing.
    --
    -- No `picker_element`, no `filter_json`: a band is handed its
    -- data by the artefact rather than discovering it by scanning,
    -- which is the whole difference from `dt_rows`. No layout mode
    -- either — a band always emits every column of the window, and a
    -- cell whose guard fails emits an empty one. What that looks
    -- like is the view's CSS.
    CREATE TABLE IF NOT EXISTS driven_band_defs (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        view_id    INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        sort_index INTEGER NOT NULL,
        name       TEXT    NOT NULL,
        -- Which alignments this band paints. Evaluated once per
        -- alignment, with `alignment.type`, the routing ids, and
        -- `colName(…)` for what each column holds.
        guard      TEXT    NOT NULL DEFAULT 'true',
        -- What a column with no `driven_band_cells` entry paints. The
        -- axis length is the driving file's, so most columns of most
        -- bands fall through to this — the ordinary case, not a gap.
        -- NULL leaves an unconfigured column blank.
        default_condition  TEXT NULL,
        default_value_json TEXT NULL,
        default_style_json TEXT NULL
    ) STRICT;
    CREATE INDEX IF NOT EXISTS idx_driven_band_defs_view
        ON driven_band_defs(view_id, sort_index);

    -- Per-column overrides, by axis position. A band may carry more
    -- than the axis has columns: a regenerated driving file that
    -- drops a witness strands whatever was configured for the column
    -- that went, and keeping the entry means restoring the witness
    -- restores its configuration with it.
    CREATE TABLE IF NOT EXISTS driven_band_cells (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        band_id    INTEGER NOT NULL
            REFERENCES driven_band_defs(id) ON DELETE CASCADE,
        sort_index INTEGER NOT NULL,
        condition  TEXT    NOT NULL DEFAULT 'true',
        value_json TEXT    NULL,
        style_json TEXT    NULL
    ) STRICT;
    CREATE INDEX IF NOT EXISTS idx_driven_band_cells_band
        ON driven_band_cells(band_id, sort_index);

    -- ----- Page-setup slots ---------------------------------------
    -- Named slots per view. `name` is the `datei-slot-{name}` class token.
    -- `(view_id, name)` UNIQUE so the CSS class is unambiguous
    -- within the view (which is the render/CSS scope). Flags are
    -- stored as INTEGER 0/1 per the SQLite boolean idiom.
    --
    -- `kind` selects the render pipeline for the slot: 'text' renders
    -- the picker-resolved subtree (the picker columns below);
    -- 'table' renders the DaTEI Table referenced by `dt_table_id`
    -- (SET NULL on table delete — the slot survives and renders an
    -- empty cell, mirroring the dangling-slot tolerance on grid items).
    -- `page_setup::create_slot` refuses a kind the view cannot hold.
    --
    -- Picker: `picker_element` is the element name (lowercased) the
    -- picker matches against; `picker_attributes_json` is an
    -- optional JSON array of `{attr, op, value?}` attribute filters
    -- evaluated by the bounded subset of
    -- `src/processing/selector_match.rs`. Each record filters on a
    -- named attribute with one of three ops: eq, present, absent.
    CREATE TABLE IF NOT EXISTS page_setup_slots (
        id                                 INTEGER PRIMARY KEY AUTOINCREMENT,
        view_id                            INTEGER NOT NULL
            REFERENCES views(id) ON DELETE CASCADE,
        name                               TEXT    NOT NULL,
        kind                               TEXT    NOT NULL DEFAULT 'text'
            CHECK (kind IN ('text', 'table', 'file_driven')),
        dt_table_id                        INTEGER NULL
            REFERENCES dt_tables(id) ON DELETE SET NULL,
        ignore_chunk_boundaries            INTEGER NOT NULL DEFAULT 0,
        dom_equivalent                     INTEGER NOT NULL DEFAULT 1,
        keep_only_targets_of_chunk_refs    INTEGER NOT NULL DEFAULT 0,
        keep_only_sources_linking_to_chunk INTEGER NOT NULL DEFAULT 0,
        unreached_entries                  TEXT    NOT NULL DEFAULT 'show'
            CHECK (unreached_entries IN ('show', 'hide')),
        picker_element                     TEXT    NOT NULL,
        picker_attributes_json             TEXT    NULL
    ) STRICT;
    CREATE UNIQUE INDEX IF NOT EXISTS page_setup_slots_view_name_uniq
        ON page_setup_slots(view_id, name);
    CREATE INDEX IF NOT EXISTS idx_page_setup_slots_view
        ON page_setup_slots(view_id);

    -- ----- Page-setup grid items ----------------------------------
    -- One row per placed cell in the list-of-rows 12-column subgrid.
    -- `row_index` is 0-based and dense across a view (no gaps).
    -- `col_start` is 0..11, `col_span` is 1..12; per row the items
    -- form a partition of 0..12 (enforced at write time in
    -- src/ir/page_setup.rs). `slot_id` binds an item to at most one
    -- slot; the same slot may bind to multiple items (different rows
    -- or positions). Deleting a slot nulls the binding rather than
    -- cascading the item away.
    CREATE TABLE IF NOT EXISTS page_setup_grid_items (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        view_id    INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        row_index  INTEGER NOT NULL,
        col_start  INTEGER NOT NULL,
        col_span   INTEGER NOT NULL,
        row_span   INTEGER NOT NULL DEFAULT 1,
        slot_id    INTEGER NULL
            REFERENCES page_setup_slots(id) ON DELETE SET NULL,
        hideable     INTEGER NOT NULL DEFAULT 0,
        toggle_label TEXT NOT NULL DEFAULT '',
        UNIQUE (view_id, row_index, col_start)
    ) STRICT;
    CREATE INDEX IF NOT EXISTS idx_page_setup_grid_items_view
        ON page_setup_grid_items(view_id, row_index, col_start);

    -- ----- Output assets (generated CSS, etc.) --------------------
    CREATE TABLE IF NOT EXISTS output_assets (
        name         TEXT PRIMARY KEY,
        view_id      INTEGER NULL REFERENCES views(id) ON DELETE CASCADE,
        bytes        BLOB    NOT NULL,
        content_type TEXT    NOT NULL,
        etag         TEXT    NOT NULL,
        updated_at   TEXT    NOT NULL DEFAULT (datetime('now'))
    );
    CREATE INDEX IF NOT EXISTS idx_output_assets_view
        ON output_assets(view_id);

    -- ----- Driving file registry -----------------------------------
    -- One row iff a view has a loaded driving file (TEI Guidelines
    -- §17.5 alignment model — see `ir::driving_file`). Not stored
    -- in `nodes`: a driving file only declares which nodes across
    -- witnesses align, it is not itself display content. `content_hash`
    -- lets a caller detect the file is unchanged and skip a reload;
    -- `loaded_at` is operator-visible provenance. PRIMARY KEY = view_id
    -- enforces "a view has at most one driving file", and a re-load
    -- replaces the row (and, via CASCADE off `driven_window`, every
    -- derived row below) wholesale.
    -- The `prev_*` columns describe the declaration this load
    -- REPLACED, captured from the outgoing row and a count of the
    -- outgoing grid just before it is cleared. They exist because the
    -- operator's real question after a re-load is not "did it load"
    -- but "did it load what I meant" — and a regeneration that
    -- silently dropped 800 windows is only visible as a delta. One
    -- generation back, not a history: the previous file is the only
    -- one the current numbers can be compared against.
    --
    -- NULL on a first load, which is why they are nullable rather
    -- than defaulted to zero: "no previous declaration" and "a
    -- previous declaration of nothing" are different states, and the
    -- second is worth reporting.
    CREATE TABLE IF NOT EXISTS driving_file_registry (
        view_id       INTEGER PRIMARY KEY REFERENCES views(id) ON DELETE CASCADE,
        original_path TEXT    NOT NULL,
        content_hash  TEXT    NOT NULL,
        loaded_at     TEXT    NOT NULL,
        prev_hash     TEXT,
        prev_loaded_at TEXT,
        prev_windows  INTEGER,
        prev_columns  INTEGER,
        prev_rows     INTEGER,
        prev_cells    INTEGER
    ) STRICT;

    -- ----- Driving-file load skips ---------------------------------
    -- What the last load of this view's driving file could not store,
    -- and why (`ir::driving_file::SkippedConstruct`). The load is
    -- permissive: a file declaring one unusable construct still yields
    -- the rest. But the enclosing `<linkGrp>` is stored before its
    -- children are walked, so a window whose children are all unread
    -- would page as legitimately empty — indistinguishable from one a
    -- generator meant to leave empty. These rows are what tells the two
    -- apart.
    --
    -- Persisted rather than returned only in the load response because
    -- the Driving File tab renders from the DB after the page reloads:
    -- a skip that lived only in that response would be gone before the
    -- operator saw it.
    --
    -- Wholesale-replaced by each load, like the rest of the grid
    -- (`driving_file::clear`) — the skips describe the file currently
    -- loaded, so a re-load that fixes them must leave none behind.
    -- `element` is the qualified name as the file spells it, so a
    -- `<tei:link>` in the wrong namespace is not reported as `link`.
    CREATE TABLE IF NOT EXISTS driving_file_skip (
        id        INTEGER PRIMARY KEY AUTOINCREMENT,
        view_id   INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        seq       INTEGER NOT NULL,
        element   TEXT    NOT NULL,
        window_id TEXT,
        reason    TEXT    NOT NULL
    ) STRICT;
    -- Read back in load order, which is document order.
    CREATE INDEX IF NOT EXISTS idx_driving_file_skip_view
        ON driving_file_skip(view_id, seq);

    -- ----- Driving-file windows -------------------------------------
    -- One row per `<linkGrp xml:id>` in the driving file's `<standOff>`.
    -- `window_id` is the `<linkGrp xml:id>` verbatim — the routing id a
    -- consumer pages by. `window_idx` is the linkGrp's position in
    -- document order, so paging can recover declaration order without
    -- re-parsing the file. `label` is `<linkGrp @n>`, operator-visible
    -- only; absent when the driving file omits `@n`.
    CREATE TABLE IF NOT EXISTS driven_window (
        view_id    INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        window_id  TEXT    NOT NULL,
        window_idx INTEGER NOT NULL,
        label      TEXT,
        PRIMARY KEY (view_id, window_id)
    ) STRICT;
    -- Paging reads a view's windows in declaration order; the key
    -- above is by `window_id`, which is a free-form `@xml:id`.
    CREATE INDEX IF NOT EXISTS idx_driven_window_order
        ON driven_window(view_id, window_idx);

    -- ----- Driving-file columns ---------------------------------------
    -- One row per entry in a `<linkGrp>`'s `@domains`, minus the
    -- leading `#`. `sort_index` is the entry's position within
    -- `@domains` — the alignment format's one contract: every `<link
    -- @target>` in the same `<linkGrp>` carries one entry per
    -- `@domains` position, in the same order. A `<link>`'s *n*-th
    -- target therefore means "this window's *n*-th column"
    -- unconditionally, without re-reading `@domains` at read time.
    -- `@domains` is declared per `<linkGrp>` (not globally), so this
    -- table — not `driven_column_meta` — is what `driven_cell.col_idx`
    -- resolves against.
    CREATE TABLE IF NOT EXISTS driven_column (
        view_id    INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        window_id  TEXT    NOT NULL,
        col_id     TEXT    NOT NULL,
        sort_index INTEGER NOT NULL,
        -- Keyed by position: the renderer reads a window's columns in
        -- `@domains` order, which is the contract. `col_id` stays
        -- unique within the window through the index below, so a
        -- driving file naming one column twice is still rejected.
        PRIMARY KEY (view_id, window_id, sort_index),
        FOREIGN KEY (view_id, window_id)
            REFERENCES driven_window(view_id, window_id) ON DELETE CASCADE
    ) STRICT;
    CREATE UNIQUE INDEX IF NOT EXISTS idx_driven_column_id
        ON driven_column(view_id, window_id, col_id);

    -- ----- Driving-file column metadata ------------------------------
    -- One row per `<witness xml:id>` anywhere under the driving file's
    -- `<teiHeader>//<listWit>` — the column declarations, independent
    -- of any one window's `@domains` subset. `decl_json` is the
    -- `<witness>` element as standalone XML: its own source text,
    -- wrapped in the namespace bindings an ancestor made when it needs
    -- them. DaTEI mandates no particular label element inside
    -- `<witness>` (a project may use `<abbr>`, `<bibl>`, plain text, or
    -- nothing at all), so the loader stores it whole and the view's
    -- heading generator decides which part of it names the column.
    CREATE TABLE IF NOT EXISTS driven_column_meta (
        view_id   INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        col_id    TEXT    NOT NULL,
        decl_json TEXT    NOT NULL,
        PRIMARY KEY (view_id, col_id)
    ) STRICT;

    -- The view's union axis: every column any window declares, in the
    -- order a reader meets them (first window that declares each, then
    -- that window's `@domains` order).
    --
    -- Derived from `driven_column`, and materialised because deriving it
    -- costs a join across every window's columns — 5,580 rows to answer
    -- a six-value question on the Bibles corpus, measured at 2.86 ms,
    -- which was 32% of the time to paint one window. The axis is the
    -- same for every window of a view, and only a driving-file load can
    -- change it, so it is computed once at load and read back here.
    --
    -- NOT `driven_column_meta`: that holds what `<listWit>` *declares*,
    -- which need not be what the windows *use*. A witness declared and
    -- never pointed at occupies no column, and a column pointed at
    -- without a declaration still does.
    CREATE TABLE IF NOT EXISTS driven_axis (
        view_id    INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        col_id     TEXT    NOT NULL,
        axis_index INTEGER NOT NULL,
        PRIMARY KEY (view_id, axis_index)
    ) STRICT;

    CREATE UNIQUE INDEX IF NOT EXISTS idx_driven_axis_col
        ON driven_axis (view_id, col_id);

    -- ----- Driving-file alignments ----------------------------------
    -- One row per `<link>` or `<ptr>` in a `<linkGrp>`. Its cells live
    -- in `driven_cell`, keyed by the same `(window_id, alignment_idx)`
    -- pair.
    --
    -- `kind` is what the file *wrote*; `type` is what the generator says
    -- it *means*. Two questions, two columns:
    --
    --   * `kind` is closed and DaTEI's own, derived from the element
    --     name. `'link'` is the assertion that N nodes correspond —
    --     positional, 1:1 with `@domains`. `'ptr'` is a single node
    --     assembled into the window, corresponding to nothing: a shared
    --     header, a note, metadata standing for every column at once.
    --   * `type` is the project's free-text vocabulary (below).
    --
    -- A band guard selects on either or both, so a file may say
    -- `type="header"` on both kinds and stay distinguishable.
    --
    -- `type` is the `<link @type>` verbatim, or NULL when the file
    -- declares none. DaTEI defines no types and enforces none — the
    -- driving file is a produced blueprint, and naming what it built
    -- is the generator's job. A band definition reads this to decide
    -- which alignments it paints; an untyped file simply has one kind
    -- of alignment, which one band definition covers.
    --
    -- Stored here rather than on `driven_cell` because a type describes
    -- the link, not each target: repeating it per column would let
    -- four copies of one fact disagree.
    CREATE TABLE IF NOT EXISTS driven_alignment (
        view_id       INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        window_id     TEXT    NOT NULL,
        alignment_id  TEXT    NOT NULL,
        alignment_idx INTEGER NOT NULL,
        kind          TEXT    NOT NULL DEFAULT 'link'
                              CHECK (kind IN ('link', 'ptr')),
        type          TEXT,
        PRIMARY KEY (view_id, window_id, alignment_idx),
        FOREIGN KEY (view_id, window_id)
            REFERENCES driven_window(view_id, window_id) ON DELETE CASCADE
    ) STRICT;
    -- The report groups a view's alignments by type.
    CREATE INDEX IF NOT EXISTS idx_driven_alignment_type
        ON driven_alignment(view_id, type);

    -- ----- Driving-file cells ----------------------------------------
    -- One row per `@target` entry of a `<link>`, and one row for a
    -- `<ptr>`'s single target. `alignment_id` is the declared
    -- `@xml:id` verbatim; `alignment_idx` is the alignment's position
    -- within its `<linkGrp>`, mirroring `window_idx`.
    --
    -- `col_idx` means two different things, and the alignment's `kind`
    -- says which. For a `<link>` it is the target's position within
    -- `@target`, which by the arity contract equals its `@domains`
    -- position in `driven_column` — the cell belongs to that column. For a
    -- `<ptr>` it is 0, unconditionally: the node enters the band at the
    -- first column, and the cell asserts nothing about that column.
    -- A ptr is not positional, so there is no column to resolve it to.
    --
    -- `pointer_text` is the target entry verbatim (e.g.
    -- `1553.xml#GEN.1.1`, or `#nil` for a declared absence) —
    -- the assertion the driving file makes, kept regardless of whether
    -- it currently resolves. `node_id` is the *resolution* of that
    -- assertion against the current `nodes` snapshot, filled in later
    -- by a separate resolve pass; NULL here means "not yet resolved",
    -- not "unresolvable". `unresolved_reason` is set only once a
    -- resolve pass has run and failed to bind the pointer.
    --
    -- `node_id` uses ON DELETE SET NULL, never CASCADE: reloading a
    -- source file deletes and reinserts its `nodes` rows, and a CASCADE
    -- here would silently delete every cell whose resolution pointed
    -- into that file, making the loss of the assertion indistinguishable
    -- from the driving file never having declared it. SET NULL instead
    -- turns a stale resolution back into "not yet resolved", so the
    -- next resolve pass can re-bind it — the assertion in `pointer_text`
    -- must outlive the resolution it currently has.
    CREATE TABLE IF NOT EXISTS driven_cell (
        view_id            INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
        window_id          TEXT    NOT NULL,
        alignment_id       TEXT    NOT NULL,
        alignment_idx      INTEGER NOT NULL,
        col_idx            INTEGER NOT NULL,
        pointer_text       TEXT    NOT NULL,
        node_id            INTEGER REFERENCES nodes(id) ON DELETE SET NULL,
        unresolved_reason  TEXT,
        -- Keyed by POSITION, not by `alignment_id`. The renderer pages a
        -- window in declaration order, and `alignment_id` is a free-form
        -- `@xml:id` whose string order need not match it — in the
        -- Bibles corpus `GEN.1.2` sorts after `GEN.1.19`. Ordering by
        -- `alignment_idx` makes that read a pure range scan instead of a
        -- sort over every cell of the view. `alignment_idx` is unique
        -- within a window by construction, so the key still
        -- identifies one cell.
        PRIMARY KEY (view_id, window_id, alignment_idx, col_idx),
        FOREIGN KEY (view_id, window_id)
            REFERENCES driven_window(view_id, window_id) ON DELETE CASCADE
    ) STRICT;
    -- Routing: `?at=` and a cited row arrive by `alignment_id`, which the
    -- key above orders by position rather than id.
    CREATE INDEX IF NOT EXISTS idx_driven_cell_alignment_id
        ON driven_cell(view_id, window_id, alignment_id);

    -- ----- Table of contents ------------------------------------------
    -- A declared navigation tree over units of one or more views. A
    -- loaded artefact like a driving file: authored outside the tool,
    -- stored as given, never derived.
    --
    -- Project-scoped, with no `view_id`: a TOC's entries may target
    -- several views, so it hangs off none of them. That is also why it
    -- survives the `DELETE FROM views` a restore runs, unlike the
    -- driving-file tables — `config_doc::apply_config` clears it
    -- explicitly so a restored project has no TOC pointing into views
    -- that no longer exist.
    --
    -- `role` is where a TOC shows: `landing` on the project's landing
    -- page, `panel` beside the views its entries name. A project holds
    -- at most one landing TOC.
    CREATE TABLE IF NOT EXISTS toc (
        id            INTEGER PRIMARY KEY AUTOINCREMENT,
        name          TEXT    NOT NULL,
        original_path TEXT    NOT NULL,
        content_hash  TEXT    NOT NULL,
        role          TEXT    NOT NULL CHECK (role IN ('landing', 'panel'))
    ) STRICT;
    -- A TOC is addressed by name, as a view is.
    CREATE UNIQUE INDEX IF NOT EXISTS toc_name_uniq ON toc(name);

    -- One row per declared `<item>`, in declaration order. `depth`
    -- carries the nesting (0 = top level) rather than a parent pointer:
    -- the declaration is walked in document order and rendered in one
    -- pass that opens and closes nesting as `depth` changes.
    --
    -- `entry_idx` is dense and counts only the entries actually stored,
    -- so a skipped `<item>` cannot leave a gap — the rule
    -- `driven_window.window_idx` follows for the same reason.
    --
    -- `kind` is `branch`, `leaf` or `line`. A branch carries its heading
    -- in `label`, no target, and in `grid` whether its children lay out
    -- as a grid. A leaf carries its target — `view_name` and, after the
    -- `#`, `fragment` (a window of a driven view, a node's durable id in
    -- any other view, `NULL` for the view itself) — and in `label` its
    -- own text when the declaration gives one; without it the TOC shows
    -- the target's label, read at render time. A line carries neither:
    -- its text and links are its `toc_part` rows.
    --
    -- `view_name` is a name, not a foreign key: a TOC outlives the
    -- views it points at, and its entries may name a view this project
    -- does not (yet) have. Resolution reports that rather than the
    -- schema forbidding it.
    CREATE TABLE IF NOT EXISTS toc_entry (
        toc_id     INTEGER NOT NULL REFERENCES toc(id) ON DELETE CASCADE,
        entry_idx  INTEGER NOT NULL,
        depth      INTEGER NOT NULL,
        kind       TEXT    NOT NULL CHECK (kind IN ('branch', 'leaf', 'line')),
        label      TEXT,
        view_name  TEXT,
        fragment   TEXT,
        grid       INTEGER NOT NULL DEFAULT 0,
        -- Reading is `WHERE toc_id = ? ORDER BY entry_idx`, which this
        -- key serves as a pure range scan; no further index.
        PRIMARY KEY (toc_id, entry_idx)
    ) STRICT, WITHOUT ROWID;

    -- The parts of a line entry, in order: a text part carries `text`;
    -- a link part carries its target (`view_name`, `fragment`, as a
    -- leaf's) and in `label` its own text, if any.
    CREATE TABLE IF NOT EXISTS toc_part (
        toc_id     INTEGER NOT NULL REFERENCES toc(id) ON DELETE CASCADE,
        entry_idx  INTEGER NOT NULL,
        part_idx   INTEGER NOT NULL,
        text       TEXT,
        view_name  TEXT,
        fragment   TEXT,
        label      TEXT,
        PRIMARY KEY (toc_id, entry_idx, part_idx)
    ) STRICT, WITHOUT ROWID;

    -- What the last load could not store, and why. Persisted rather
    -- than returned only in the load response, so the operator still
    -- sees it after a reload — `driving_file_skip` exists for the same
    -- reason.
    CREATE TABLE IF NOT EXISTS toc_skip (
        toc_id    INTEGER NOT NULL REFERENCES toc(id) ON DELETE CASCADE,
        skip_idx  INTEGER NOT NULL,
        element   TEXT    NOT NULL,
        reason    TEXT    NOT NULL,
        PRIMARY KEY (toc_id, skip_idx)
    ) STRICT, WITHOUT ROWID;

    -- ----- Image maps (loaded artefact) ------------------------------
    -- What each loaded image map says (`ir::image_map`), written only by
    -- its loader, which replaces a map's rows wholesale. Project-scoped
    -- like a TOC, so `config_doc::apply_config` clears them explicitly.
    -- `content_hash` covers the map's bytes and, in source order, each
    -- table's path and bytes.
    CREATE TABLE IF NOT EXISTS image_map (
        id            INTEGER PRIMARY KEY AUTOINCREMENT,
        name          TEXT    NOT NULL UNIQUE,
        original_path TEXT    NOT NULL,
        content_hash  TEXT    NOT NULL
    ) STRICT;

    -- A map's sources in declaration order. `template` and `permalink`
    -- are URL templates; `table_path` is the logical path of its table.
    CREATE TABLE IF NOT EXISTS image_map_source (
        map_id        INTEGER NOT NULL REFERENCES image_map(id) ON DELETE CASCADE,
        source_idx    INTEGER NOT NULL,
        name          TEXT    NOT NULL,
        kind          TEXT    NOT NULL CHECK (kind IN ('iiif_image')),
        iiif_version  INTEGER NOT NULL CHECK (iiif_version IN (2, 3)),
        template      TEXT    NOT NULL,
        table_path    TEXT,
        label         TEXT,
        licence       TEXT,
        permalink     TEXT,
        PRIMARY KEY (map_id, source_idx),
        UNIQUE (map_id, name)
    ) STRICT, WITHOUT ROWID;

    -- A map's rules in declaration order, the order an anchor's images
    -- are bound in. `key_parts` is the JSON of `image_map::KeyPart`s,
    -- `streams` a JSON list of element names; `source` and `fallback`
    -- name a source and a rule of the same map.
    CREATE TABLE IF NOT EXISTS image_map_rule (
        map_id     INTEGER NOT NULL REFERENCES image_map(id) ON DELETE CASCADE,
        rule_idx   INTEGER NOT NULL,
        name       TEXT    NOT NULL,
        selector   TEXT    NOT NULL,
        key_parts  TEXT    NOT NULL,
        source     TEXT    NOT NULL,
        role       TEXT    NOT NULL,
        scope      TEXT    NOT NULL CHECK (scope IN ('milestone', 'element')),
        streams    TEXT    NOT NULL,
        label      TEXT,
        fallback   TEXT,
        PRIMARY KEY (map_id, rule_idx),
        UNIQUE (map_id, name)
    ) STRICT, WITHOUT ROWID;

    -- The rows of each source's table, in file order (`row_idx`); `line`
    -- is where the record starts, for reports.
    CREATE TABLE IF NOT EXISTS image_map_table_row (
        map_id      INTEGER NOT NULL REFERENCES image_map(id) ON DELETE CASCADE,
        source_idx  INTEGER NOT NULL,
        row_idx     INTEGER NOT NULL,
        line        INTEGER NOT NULL,
        key         TEXT    NOT NULL,
        value       TEXT    NOT NULL,
        label       TEXT,
        PRIMARY KEY (map_id, source_idx, row_idx)
    ) STRICT, WITHOUT ROWID;
    -- The resolve pass looks a key's rows up (`ir::image_resolve`).
    CREATE INDEX IF NOT EXISTS idx_image_map_table_row_key
        ON image_map_table_row(map_id, source_idx, key, row_idx);

    -- ----- Images (derived) ------------------------------------------
    -- The images the loaded maps bind to the edition's anchor elements,
    -- written and removed only by `ir::image_resolve` (or with their map),
    -- from `nodes` and the map's rows, never onto `nodes` or `attributes`. `id` is assigned by the resolve
    -- pass in its total order, not by SQLite; a later resolve may renumber
    -- an image, so an id is no address.
    --
    -- One image per distinct address of a map's source: `value` is the
    -- table row's value, '' for a source without a table, so a key with
    -- several rows has several images. `label` is the row's. `route_key`
    -- is the image's address in a reading route, unique in the project:
    -- derived from (map name, source, key, value), so a rebuild keeps it
    -- (`ir::image_resolve::route_key`).
    CREATE TABLE IF NOT EXISTS image (
        id          INTEGER PRIMARY KEY,
        map_id      INTEGER NOT NULL REFERENCES image_map(id) ON DELETE CASCADE,
        source      TEXT    NOT NULL,
        key         TEXT    NOT NULL,
        value       TEXT    NOT NULL,
        service_url TEXT    NOT NULL,
        full_url    TEXT    NOT NULL,
        permalink   TEXT,
        label       TEXT,
        route_key   TEXT    NOT NULL UNIQUE,
        UNIQUE (map_id, source, key, value)
    ) STRICT;

    -- Which anchor binds which image, and the range of its file it
    -- governs: `[governs_from, governs_to]` in `doc_order`, inclusive.
    -- `stream_root` is the stream container the anchor lies in, NULL for
    -- the file's main stream. `ordinal` orders a node's images within one
    -- map (rule order, then table-row order); `label` is the rule's,
    -- which the image's own label takes precedence over. `number` is the
    -- anchor's place (1-based) among its file's anchors of its role, in
    -- the read order (`governs_from`, map name, `ordinal`): the number an
    -- unlabelled image is named by, set by the resolve after every write
    -- and when a map is cleared (`ir::image_resolve::number_anchors`).
    --
    -- Keyed by node so that deleting a file's nodes finds their anchors
    -- through the key: a `nodes` delete checks this table once per row.
    CREATE TABLE IF NOT EXISTS image_anchor (
        node_id        INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
        image_id       INTEGER NOT NULL REFERENCES image(id) ON DELETE CASCADE,
        role           TEXT    NOT NULL,
        source_file_id INTEGER NOT NULL,
        stream_root    INTEGER,
        ordinal        INTEGER NOT NULL,
        governs_from   INTEGER NOT NULL,
        governs_to     INTEGER NOT NULL,
        label          TEXT,
        number         INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (node_id, image_id, role)
    ) STRICT, WITHOUT ROWID;
    -- Serves both interval reads (`ir::image_query`), over milestone and
    -- nested element ranges alike, which name it with `INDEXED BY`.
    CREATE INDEX IF NOT EXISTS idx_image_anchor_range
        ON image_anchor(source_file_id, governs_from, governs_to, stream_root);
    -- Serves the cascade from `image`.
    CREATE INDEX IF NOT EXISTS idx_image_anchor_image
        ON image_anchor(image_id);

    -- ----- Search index (derived) -----------------------------------
    -- The project's full-text search index over its views, written only
    -- by `ir::search_index`. No `search_*` table has a foreign key: an
    -- `ON DELETE CASCADE` would delete `search_segments` rows behind the
    -- external-content `search_fts` table's back and corrupt it, and leave
    -- the contentless `search_case_fts` matching rows that are gone, so
    -- the index is cleared explicitly (`db::clear_built_indexes`).

    -- One row per search string, keyed by (view_id, file_id,
    -- segment_seq, reading_index); `segment_seq` counts within one
    -- (view, file). `unit` is the `route_map` chunk index (0 for a
    -- view that is one whole unit), or for a `file_driven` view a
    -- `search_window_sets.set_id`. `anchor_node_id` is NULL for loose
    -- text. `readings`
    -- holds one label per line: element \t role \t wit (empty when the
    -- reading has none). `case_forms`, `dipl` and `norm` are the tokens
    -- joined by single spaces. `spans` is little-endian: u32 token count;
    -- per token u32 span count; per span i64 text_node_id, i64 doc_order
    -- (of that text node), u32 char_start, u32 char_end, u32
    -- ancestor_set_id.
    -- `norm`, `norm_case` and `norm_spans` are the normalized token
    -- sequence: where a profile rule has `normalized_from`, an element
    -- gives the value of that attribute in place of its content, and the
    -- sequence differs from the source sequence (`case_forms`, `dipl`,
    -- `spans`). `norm_case` is its tokens' case-kept normalized forms,
    -- aligned with `norm`. `norm_spans` has the encoding of `spans`, over
    -- the normalized sequence, and is NULL when the two sequences are the
    -- same: the spans of the normalized form are then `spans`.
    -- `src_norm` and `src_norm_case` are the source sequence's tokens in
    -- their normalized and case-kept normalized forms, aligned with
    -- `spans`; both are empty when the two sequences are the same, since
    -- `norm` and `norm_case` then hold them.
    CREATE TABLE IF NOT EXISTS search_segments (
        id             INTEGER PRIMARY KEY,
        view_id        INTEGER NOT NULL,
        file_id        INTEGER NOT NULL,
        segment_seq    INTEGER NOT NULL,
        reading_index  INTEGER NOT NULL,
        unit           INTEGER NOT NULL,
        anchor_node_id INTEGER,
        readings       TEXT    NOT NULL,
        case_forms     TEXT    NOT NULL,
        dipl           TEXT    NOT NULL,
        norm           TEXT    NOT NULL,
        spans          BLOB    NOT NULL,
        norm_case      TEXT    NOT NULL,
        norm_spans     BLOB,
        src_norm       TEXT    NOT NULL,
        src_norm_case  TEXT    NOT NULL
    ) STRICT;
    CREATE INDEX IF NOT EXISTS idx_search_segments_seq
        ON search_segments(view_id, file_id, segment_seq);

    -- The FTS5 index over `search_segments.norm`, `.dipl` and `.src_norm`. A token
    -- holds no whitespace, and every ASCII punctuation character is a
    -- token character here, so whitespace alone splits and each FTS term
    -- is one token as `search_strings` produced it. `ascii` keeps every
    -- non-ASCII character as given (`unicode61` folds ſ to s, ς to σ and
    -- ẞ to ß even with `remove_diacritics 0`). `search_case_fts` uses the
    -- same tokenizer: keep the two identical.
    CREATE VIRTUAL TABLE IF NOT EXISTS search_fts USING fts5(
        norm, dipl, src_norm,
        content = 'search_segments', content_rowid = 'id',
        detail = full, columnsize = 0,
        tokenize = "ascii tokenchars '!""#$%&''()*+,-./:;<=>?@[\]^_`{|}~'"
    );

    -- The FTS5 index over the case forms of `search_segments` (same
    -- rowid), for case-sensitive search: each ASCII capital A–Z is
    -- written as its tag character U+E0041–U+E005A
    -- (`search_index::case_term`), which `ascii` does not fold. The
    -- tokenizer is `search_fts`'s. Contentless: matching reads its rowids
    -- only.
    CREATE VIRTUAL TABLE IF NOT EXISTS search_case_fts USING fts5(
        case_forms,
        content = '',
        detail = full, columnsize = 0,
        tokenize = "ascii tokenchars '!""#$%&''()*+,-./:;<=>?@[\]^_`{|}~'"
    );

    -- The FTS5 index over `search_segments.norm_case` and `.src_norm_case`
    -- (same rowid): the case-sensitive index of the normalized sequence and
    -- of the source sequence's normalized forms, written like
    -- `search_case_fts`.
    CREATE VIRTUAL TABLE IF NOT EXISTS search_norm_case_fts USING fts5(
        norm_case, src_norm_case,
        content = '',
        detail = full, columnsize = 0,
        tokenize = "ascii tokenchars '!""#$%&''()*+,-./:;<=>?@[\]^_`{|}~'"
    );

    -- 1:1 with `search_segments` (same id): the columns a query filters
    -- on, narrow enough to scan. `ancestor_mask` ORs, over every span,
    -- `1 << atom_id` for each atom id below 63 of the span's ancestor
    -- set; an atom id of 63 or more sets bit 63, which means "decode the
    -- spans". The u64 mask is stored as i64, so bit 63 is the sign bit.
    -- `doc_first` and `doc_last` are the `doc_order` of the first and the
    -- last text node of the row's spans. `unit` and `last_unit` are as
    -- `search_segments.unit`.
    CREATE TABLE IF NOT EXISTS search_rows (
        id            INTEGER PRIMARY KEY,
        view_id       INTEGER NOT NULL,
        file_id       INTEGER NOT NULL,
        segment_seq   INTEGER NOT NULL,
        unit          INTEGER NOT NULL,
        last_unit     INTEGER NOT NULL,
        ancestor_mask INTEGER NOT NULL,
        doc_first     INTEGER NOT NULL,
        doc_last      INTEGER NOT NULL
    ) STRICT;

    -- One row per distinct (case_form, dipl, norm), with its token count.
    CREATE TABLE IF NOT EXISTS search_vocab (
        case_form TEXT    NOT NULL,
        dipl      TEXT    NOT NULL,
        norm      TEXT    NOT NULL,
        freq      INTEGER NOT NULL,
        PRIMARY KEY (case_form, dipl, norm)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS idx_search_vocab_dipl ON search_vocab(dipl);
    CREATE INDEX IF NOT EXISTS idx_search_vocab_norm ON search_vocab(norm);

    -- The tokens of the normalized sequence (`search_segments.norm_case`)
    -- and, where the two sequences differ, the normalized forms of the
    -- source sequence (`src_norm_case`): one row per distinct (norm_case,
    -- norm), with its token count. The FST is built from its `norm`.
    CREATE TABLE IF NOT EXISTS search_norm_vocab (
        norm_case TEXT    NOT NULL,
        norm      TEXT    NOT NULL,
        freq      INTEGER NOT NULL,
        PRIMARY KEY (norm_case, norm)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS idx_search_norm_vocab_norm ON search_norm_vocab(norm);

    -- The interned ancestor atoms and sets a span's `ancestor_set_id`
    -- names, with the ids `search_strings::AncestorSets` assigned.
    CREATE TABLE IF NOT EXISTS search_ancestor_atoms (
        id   INTEGER PRIMARY KEY,
        atom TEXT    NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS search_ancestor_sets (
        set_id  INTEGER NOT NULL,
        atom_id INTEGER NOT NULL,
        PRIMARY KEY (set_id, atom_id)
    ) STRICT, WITHOUT ROWID;

    -- An `fst::Set` over the distinct terms of `search_norm_vocab.norm`.
    CREATE TABLE IF NOT EXISTS search_fst (
        id    INTEGER PRIMARY KEY CHECK (id = 1),
        bytes BLOB    NOT NULL
    ) STRICT;

    -- The units of `file_driven` views: their `search_segments.unit`,
    -- `search_rows.unit` and `search_rows.last_unit` are a `set_id`, one
    -- row per window of the set, by its declared `window_id`.
    CREATE TABLE IF NOT EXISTS search_window_sets (
        view_id   INTEGER NOT NULL,
        set_id    INTEGER NOT NULL,
        window_id TEXT    NOT NULL,
        PRIMARY KEY (view_id, set_id, window_id)
    ) STRICT, WITHOUT ROWID;

    -- What the build reports: `cap` (one row per segment with more
    -- readings than the cap) and `outside_windows` (per searched
    -- `file_driven` view, the text that lies in no window; `file_id` and
    -- `segment_seq` NULL).
    CREATE TABLE IF NOT EXISTS search_diagnostics (
        kind        TEXT    NOT NULL,
        view_id     INTEGER NOT NULL,
        file_id     INTEGER,
        segment_seq INTEGER,
        message     TEXT    NOT NULL
    ) STRICT;

    -- The build's record: the fingerprint of its inputs (hex), the
    -- engine version, when it ran and what it wrote.
    CREATE TABLE IF NOT EXISTS search_index_meta (
        id             INTEGER PRIMARY KEY CHECK (id = 1),
        fingerprint    TEXT    NOT NULL,
        engine_version INTEGER NOT NULL,
        built_at       TEXT    NOT NULL,
        segment_count  INTEGER NOT NULL,
        row_count      INTEGER NOT NULL,
        term_count     INTEGER NOT NULL,
        cap_count      INTEGER NOT NULL
    ) STRICT;

    -- The build's fingerprint in parts: one row per input group, its
    -- name (`engine`, `profile`, `whitespace`, `views`, `view:<id>`,
    -- `file:<id>`) and hex digest. Compared part by part with the
    -- current inputs to name what changed since the build.
    CREATE TABLE IF NOT EXISTS search_index_inputs (
        part   TEXT PRIMARY KEY,
        digest TEXT NOT NULL
    ) STRICT, WITHOUT ROWID;

    -- ----- Field values (derived) -----------------------------------
    -- The values of every field of every unit of a view with fields,
    -- written only by `ir::fields_index`. No `field_*` table has a foreign
    -- key: the tables are cleared explicitly, with the search index
    -- (`db::clear_built_indexes`).

    -- One row per distinct value of a field in a unit (`root_node_id` is
    -- the unit's `route_map` root), `seq` its order of first occurrence in
    -- the unit. `value` is as read, whitespace collapsed. `num_lo` and
    -- `num_hi` hold a number (both equal) or a date range as day numbers;
    -- NULL is an open bound, and both are NULL for a text value.
    CREATE TABLE IF NOT EXISTS field_values (
        view_id      INTEGER NOT NULL,
        root_node_id INTEGER NOT NULL,
        field_id     TEXT    NOT NULL,
        seq          INTEGER NOT NULL,
        value        TEXT    NOT NULL,
        num_lo       REAL,
        num_hi       REAL,
        PRIMARY KEY (view_id, root_node_id, field_id, seq)
    ) STRICT, WITHOUT ROWID;

    -- The build's record: the fingerprint of its inputs (hex) and when it
    -- ran.
    CREATE TABLE IF NOT EXISTS field_meta (
        id          INTEGER PRIMARY KEY CHECK (id = 1),
        fingerprint TEXT NOT NULL,
        built_at    TEXT NOT NULL
    ) STRICT;

    -- The build's fingerprint in parts: one row per input group, its name
    -- (`engine`, `whitespace`, `fields:<view>`, `units:<view>`,
    -- `labels:<view>`, `orders:<view>`, `file:<id>`) and hex digest.
    -- Compared part by part with the current inputs to name what changed.
    CREATE TABLE IF NOT EXISTS field_inputs (
        part   TEXT PRIMARY KEY,
        digest TEXT NOT NULL
    ) STRICT;
    -- ----- Prepared navigation (derived) ----------------------------
    -- The painted rows of a DaTEI table, written only by
    -- `ir::nav_prepared`: one `nav_prepared_tables` row per table (per
    -- unit for a table restricted to the current chunk), its rows in
    -- `nav_prepared_rows`. A row holds its cells' markup with the carried
    -- query suffix, the project's root and the current-link attributes as
    -- markers, so one pass over the rows places the current entry for any
    -- unit. `reference_bound` is 1 when a cell paints a node part holding an
    -- element a reference row matches. `unit_pos` is -1
    -- for a table that paints the same rows in every unit. No foreign keys:
    -- the tables are cleared explicitly (`db::clear_built_indexes`).
    CREATE TABLE IF NOT EXISTS nav_prepared_tables (
        view_id     INTEGER NOT NULL,
        table_id    INTEGER NOT NULL,
        unit_pos    INTEGER NOT NULL,
        name        TEXT    NOT NULL,
        guard       INTEGER NOT NULL,
        reference_bound INTEGER NOT NULL,
        claimed_ids TEXT    NOT NULL,
        PRIMARY KEY (view_id, table_id, unit_pos)
    ) STRICT, WITHOUT ROWID;

    -- `level` and `durable_id` NULL when the row has none; `unit_target` is
    -- the position of the first unit holding the row's node, NULL when it
    -- has none; `cells` is a JSON array of `[number, markup]`.
    CREATE TABLE IF NOT EXISTS nav_prepared_rows (
        view_id     INTEGER NOT NULL,
        table_id    INTEGER NOT NULL,
        unit_pos    INTEGER NOT NULL,
        ord         INTEGER NOT NULL,
        row_token   TEXT    NOT NULL,
        level       INTEGER,
        durable_id  TEXT,
        unit_target INTEGER,
        cells       TEXT    NOT NULL,
        PRIMARY KEY (view_id, table_id, unit_pos, ord)
    ) STRICT, WITHOUT ROWID;

    -- The preparation's record: the fingerprint of its inputs (hex), the
    -- engine version and when it ran.
    CREATE TABLE IF NOT EXISTS nav_prepared_meta (
        id             INTEGER PRIMARY KEY CHECK (id = 1),
        fingerprint    TEXT    NOT NULL,
        engine_version INTEGER NOT NULL,
        built_at       TEXT    NOT NULL
    ) STRICT;

    -- The fingerprint in parts (`engine`, `views`, `view:<id>`,
    -- `file:<id>`), compared part by part with the current inputs to name
    -- what changed.
    CREATE TABLE IF NOT EXISTS nav_prepared_inputs (
        part   TEXT PRIMARY KEY,
        digest TEXT NOT NULL
    ) STRICT, WITHOUT ROWID;
"##;

/// Initialise the schema on a fresh or already-open connection.
///
/// Runs `SCHEMA_DDL` unconditionally inside a single transaction, then
/// stamps the current [`SCHEMA_VERSION`] into SQLite's native
/// `PRAGMA user_version` (idempotent: writes the same integer on every
/// call). Every DDL statement uses `IF NOT EXISTS`, so re-running it on
/// a DB whose shape already matches is a no-op for the DDL. `IrDb::open`
/// calls it only for a new file (`user_version` 0).
///
/// `user_version` is used (not a `project_meta` row) because:
/// - It is atomic with the DB file: every backup, copy, and corrupt recovery carries the version
///   with the data.
/// - It is one PRAGMA read away (`IrDb::schema_version`), so a file of another version is detected
///   cheaply.
/// - SQLite reserves the lower 32-bit unsigned-int range for application use; there is no risk of
///   collision with engine internals.
pub fn init_schema(conn: &mut Connection) -> Result<(), IrError> {
    let tx = conn.transaction()?;
    tx.execute_batch(SCHEMA_DDL)?;
    // `PRAGMA user_version` cannot be set via a parameter binding; the
    // literal is built from the const so a future bump only needs to
    // edit one line.
    tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;
    tx.commit()?;
    Ok(())
}
