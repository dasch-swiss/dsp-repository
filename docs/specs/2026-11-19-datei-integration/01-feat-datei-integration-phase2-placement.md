# Phase 2 placement table

Source: dsp-incubator@dfa37550 `da-tei/crates/{datei-engine,datei-presenter}/src`. Generated from each module's
`use crate::…`/`super::…` edges and external crates (`tools/deps.py` in the executor's scratch), then decided by the
rules: `datei-ports` std only; `datei-core` no database crate, no Maud, no web framework, no `std::fs`; `datei-store`
reads plus the write that finishes a model (and opening, pragmas, schema: `IrDb`); `datei-store-build` writes;
`datei-web` views (Maud), no database crate; `datei-server` routes, the presenter's SQL until DEV-7939, filesystem work.
The engine has no `std::fs`/`Command` use at the pin (its `clippy.toml` already refused it).

How a split module keeps its paths: each crate keeps the engine's module tree for what it owns, and re-exports the
lower crate's module at the same path (`pub use datei_core::ir::types;`), so `crate::ir::types::X` resolves in every
crate. A mixed module is split into a lower-crate file and a higher-crate file that starts with
`pub use datei_<lower>::<path>::*;`.

## Engine modules

| module (engine `src/`) | crate | note |
|---|---|---|
| `shortcode` | ports | replaced by `datei_ports::Shortcode` |
| `files::port` | ports | replaced by `datei_ports::{FileSource, PortError}`; `NotUtf8` moves to `ProjectFilesError` |
| `files::path` | ports | `LogicalPath` (serde moves to core as a `with` helper) |
| `files::{mod, layout, project}` | core | `LayoutError`, `FileLayout`, `FileRole`, `ProjectFiles`, `ProjectFilesError` |
| `files::memory` | core (testonly) | replaced by a builder over `datei_ports_fake` |
| `chrome_contract`, `chrome_theme`, `output::{svg_sanitise, bundled_fonts}`, `ir::fingerprint_encoder` | core | known case; with insta snapshots and `tests/fixtures/themes/` |
| `config::{mod, project}` | core | uses `ir::types::SlotPickerAttribute` (core) |
| `config::display_unit` | core | known case: `ViewSpec` (type) to core, its SQL materialisation to store |
| `core::{error, model}` | core | `core::error` uses only the core error |
| `odd::*`, `tei::*`, `prefix` | core | `prefix` cites `css_writer` in a doc comment only |
| `output::{available_fonts_catalog, css_font_scan, default_css}` | core | `default_css` cites `edited_css_seed` in a doc comment only |
| `processing::*` except `css_writer` | core | `definition_validate` uses `DrivenGridDef`, `DtTableDef`/`DtCellDef`, `page_setup::name_error`: those types and that fn move to core |
| `processing::css_writer` | split | pure CSS writing to core; its three `&Connection` fns to store (reads) |
| `ir::types` | core | known case: `impl ToSql/FromSql for Gap` dropped (orphan rule); store binds `gap as i64` |
| `ir::error` | split | known case: `CoreError` (core, no rusqlite) and `IrError` (store), which repeats each `CoreError` variant under its name (`From<CoreError>` maps by name) and adds `Sqlite`, `Corrupt`, `SqliteConstraint`, `Pool`, `SearchIndexCorrupt`; `NavigationOutOfDate` (with `nav_prepared::Cause`) and `NavigationNotPrepared` stay in `IrError` (raised by store reads) |
| `ir::{content_model, dt_file_selection, durable_id, fields, prefixdef, selector_tokens, text_collapse, search_result_sets}` | core | `selector_tokens` cites `pipeline` in a doc comment only; `search_result_sets` needs `search_dimensions`' pure parser (to core) |
| `ir::search_profile` | core | `search_index::is_tag_capital` (pure) to core |
| `ir::declaration_context` | core | needs `driving_file`'s pure types (to core) |
| `ir::search_strings::{ancestors, chars, forms, readings}` + pure part of `mod.rs` | core | known case; `walk.rs`, `windows.rs` and `mod.rs`'s SQL to store (they only read) |
| `ir::search_query::{parse, text}` | core | |
| `ir::search_query::*` (rest), `ir::search_dimensions` (SQL) | store | reads |
| `ir::fields_index::values` | core | |
| `ir::fields_index::{read, status, units, fingerprint, extract}` | store | reads |
| `ir::fields_index::{mod, build}` | store-build | writes |
| `ir::search_index::{fingerprint, status}` | store | reads (`status`' one write goes to store-build) |
| `ir::search_index::{mod, build}` | store-build | writes |
| `ir::schema` | store | `IrDb` creates the schema |
| `ir::readonly` | store | the read-only pool; becomes `ReadModel` |
| `ir::{chunk_label_persist, container, cross_view, driven_band_counts, driving_file_report, dt_scope, presence, toc_read, view_spec (SQL), driven_grid_read}` | store | reads |
| `ir::{db, view_config, page_setup, view_files, view_edited_styles, driven_grid, lifecycle, nav_prepared, header, config_doc, chunk_labels, chunk_orders, driving_file, driving_file_resolve, dt_tables, edited_css_seed, indexes, load, node_marker_classes, output, query, registers, resolve, route, spacing, toc, unit_transfer}` | split | reads to store, writes to store-build, by function; `IrDb`'s connection and transaction accessors stay public; `get_theme_toml_in_conn` store, `set_theme_toml_in_conn` store-build |
| `ir::materialise`, `pipeline`, `rebuild` | store-build | the Rebuild and its steps |
| `ir::convert_config` | store-build | the configuration format converter, beside `config_doc` |
| `ir::lifecycle` | split | its `tokio::sync::Mutex` notes concern the configurator; the finishing write (checkpoint, journal mode) is `IrDb`'s, in store |
| `viewer::nav_prepare` | store-build | known case (R4): calls store reads + core painting + `nav_prepared::store_table` |
| `viewer::dt_printer` | split | known case (R4): reads (table definition, rows' nodes, file names, route map) to store, painting to core; the rest of the printer is Phase 3 (web) |
| `viewer::entity_links` | split | `EntityLinkCtx::build` (reads) to store, the context type to core |
| `viewer::slot_render` | split | `rebuild_slot_relocation_membership_in_conn` to store-build; `apply_ref_filters`, `resolve_slot_root` to store; rendering Phase 3 |
| `viewer::{carried_query, column_control, render, render_chunk}` `impl IrDb` blocks | left out | configurator and test wrappers over render functions; Phase 3 decides with the renderer |
| `viewer::{render, milestone_stamp, entity_links, relation_facts}`, `render_chunk::{unit_range, reopened_chain}` | store | the reads the table painting (R4) uses |
| `viewer::link_report` | left out | configurator only (Phase 3b) |
| `viewer::*` (rest) | web (Phase 3) | |

## Presenter modules (Phase 3)

| module (presenter `src/`) | crate |
|---|---|
| `serve::{finder::page, search, search::help, search::results, unit_list}`, `search_page` | web (views) / server (handlers), split in Phase 3 |
| `serve`, `serve::{index, finder, theme, base, project_root, header_links, reading_state}`, `search_service`, `search_url`, `datastar` | server |
| `serve::reproduction` | server, `testonly` helper |
| `bin::tei-serve` | dropped (ADR-0009) |
| `bin::tei-compare` | testonly tool (Phase 3) |

## Tests

The engine's integration tests go to the lowest crate that compiles them (core, store, store-build), one test
binary each; those that render through the viewer wait for `datei-web` (Phase 3), those that read testcorpora or
datei-test-support's Parzival transcriptions for Phase 3b. The list is in the test move's commit body.
