//! The worked example, end to end (PRD §8 items 1, 9, 10).
//!
//! Every other DaTEI Table test isolates one mechanism. This one walks
//! the scenario the feature was specified around, in one table, through
//! the whole stack: load → configuration → render, then the same
//! chunk through the read-only presenter handle.
//!
//! The three rows are the PRD's:
//!
//! | row | element | narrows | paints |
//! |---|---|---|---|
//! | `pagebreak` | `pb` | — | a label derived from `@xml:id` by regex |
//! | `verse` | `l` | `xml:id matches ^d_\d+\.\d+$` | the verse subtree |
//! | `divider` | `l` | same filter, `matches(node.id, "\\.30$")` | an empty cell |
//!
//! Configuration goes in through direct IR writes rather than the HTTP
//! API, so this test does not depend on the web layer. Assertions are on
//! DOM structure and `datei-table-*` class tokens; the composed stylesheet is
//! `composer_dt_block.rs`'s subject.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::readonly::{JournalMode, ReadDb, ReadModel};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, SlotKind, ViewId};
use datei_web::viewer::{render_html_for_chunk, HighlightSpec, RequestParams};
use tempfile::TempDir;

use crate::support::render::RenderExt;

/// Two thirty-verse strophes, abbreviated to their first, `.29` and
/// `.30` verses, with page breaks between them and one marginalia `<l>`
/// whose id carries the `-01` suffix the verse filter must exclude.
const WITNESS: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb xml:id="d005"/>
<l xml:id="d_1.01-01"><note type="Marginalie">Gagmvret</note></l>
<l xml:id="d_1.01">ir sult mich des geniezen lan</l>
<l xml:id="d_1.29">der site ist niht guot</l>
<l xml:id="d_1.30">daz ist der strophen ende</l>
<pb xml:id="d006"/>
<l xml:id="d_2.01">ein ander teil beginnet hie</l>
<l xml:id="d_2.30">und wider ein ende</l>
</body></text></TEI>"#;

/// The label the pagebreak row derives: `d005` → `--- Blatt 5 ---`.
const BLATT_5: &str = "--- Blatt 5 ---";
const BLATT_6: &str = "--- Blatt 6 ---";

fn worked_example() -> DtTableDef {
    DtTableDef {
        name: "painted".into(),
        containment_path: None,
        // All bound TEI files (null now means "none").
        file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::All.to_json(),
        // The whole file in one render, so the two strophes and both
        // page breaks are visible to one set of assertions.
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: None,
        rows: vec![
            DtRowDef {
                name: "pagebreak".into(),
                picker_element: "pb".into(),
                filter_json: None,
                condition: "true".into(),
                style_json: None,
                level: None,
                cells: vec![DtCellDef {
                    condition: "true".into(),
                    value_json: Some(
                        r#"[{"type":"text","value":"--- Blatt "},
                            {"type":"attribute_ref","attribute":"xml:id",
                             "regex":{"type":"sub","pattern":"^d0*","replacement":""}},
                            {"type":"text","value":" ---"}]"#
                            .into(),
                    ),
                    style_json: None,
                }],
            },
            DtRowDef {
                name: "verse".into(),
                picker_element: "l".into(),
                filter_json: Some(r#"[{"attr":"xml:id","op":"matches","value":"^d_\\d+\\.\\d+$"}]"#.into()),
                condition: "true".into(),
                style_json: None,
                level: None,
                cells: vec![DtCellDef {
                    condition: "true".into(),
                    value_json: Some(r#"[{"type":"node"}]"#.into()),
                    style_json: None,
                }],
            },
            // Below the verse row, so on a `.30` verse the verse fires
            // first and the divider lands after it.
            DtRowDef {
                name: "divider".into(),
                picker_element: "l".into(),
                filter_json: Some(r#"[{"attr":"xml:id","op":"matches","value":"^d_\\d+\\.\\d+$"}]"#.into()),
                condition: r#"matches(node.id, "\\.30$")"#.into(),
                style_json: None,
                level: None,
                cells: vec![DtCellDef { condition: "true".into(), value_json: None, style_json: None }],
            },
        ],
    }
}

/// Load, bind, route, and configure a Table slot carrying the worked
/// example. Returns the writer open so the caller can render through it
/// before closing (the WAL ordering `viewer_handle_equivalence.rs`
/// documents).
fn seed() -> (TempDir, std::path::PathBuf, IrDb, ViewId) {
    let tmp = TempDir::new().expect("tempdir");
    let db_path = tmp.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open db");

    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, WITNESS, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("witness-d").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");

    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        page_setup::seed_default(tx.conn(), view)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        let table = dt_tables::create_table(tx.conn(), view, "painted")?;
        dt_tables::save_definition(tx.conn(), table, &worked_example())?;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "main",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
        Ok(())
    })
    .expect("configure");

    (tmp, db_path, db, view)
}

/// The sequence of row names in the painted output, in order, with the
/// firing that carries a given verse marked `*`.
fn row_sequence(html: &str, marked_verse: &str) -> Vec<String> {
    html.split(r#"<div class="datei-table-row datei-table-row-"#)
        .skip(1)
        .map(|chunk| {
            let name = chunk.split('"').next().unwrap_or_default().to_string();
            let own = chunk.split("</div>").next().unwrap_or_default();
            if own.contains(marked_verse) {
                format!("{name}*")
            } else {
                name
            }
        })
        .collect()
}

/// PRD §8 item 1: page-break labels between verses, every verse
/// painted, a divider after each `.30` verse — in that order.
#[test]
fn the_worked_example_paints_labels_verses_and_dividers_in_order() {
    let (_tmp, _db_path, db, view) = seed();
    let html = db.render_html_for_chunk(view, 0).expect("render");

    // The derived labels, one per page break.
    assert!(html.contains(BLATT_5) && html.contains(BLATT_6), "{html}");

    // Every verse, and the marginalia `l` excluded by the filter —
    // item 2's allowlist, holding inside the full scenario.
    for verse in [
        "ir sult mich des geniezen lan",
        "der site ist niht guot",
        "daz ist der strophen ende",
        "ein ander teil beginnet hie",
        "und wider ein ende",
    ] {
        assert!(html.contains(verse), "missing verse {verse:?}: {html}");
    }
    assert!(!html.contains("Gagmvret"), "the -01 marginalia verse must not paint: {html}");

    // The full firing sequence: a label, then verses in document order,
    // with a divider immediately after each `.30`.
    assert_eq!(
        row_sequence(&html, "daz ist der strophen ende"),
        vec![
            "pagebreak", // d005
            "verse",     // d_1.01
            "verse",     // d_1.29
            "verse*",    // d_1.30 — the tied node, verse row fires first
            "divider",   // …then its divider
            "pagebreak", // d006
            "verse",     // d_2.01
            "verse",     // d_2.30
            "divider",   // …and its divider
        ],
        "the three rows must interleave in document order, with each \
         divider after the verse it follows:\n{html}"
    );

    // Exactly one divider per `.30` verse, and the divider cell is
    // present but empty (item 4, inside the full scenario).
    assert_eq!(html.matches("datei-table-row-divider").count(), 2, "{html}");
    assert!(
        html.contains(r#"<span class="datei-table-cell datei-table-cell-divider-1"></span>"#),
        "the divider paints an empty, stylable cell: {html}"
    );
}

/// PRD §8 item 9: one Text slot and one Table slot in one grid, both
/// rendering against the same `chunk=N`.
#[test]
fn a_mixed_grid_renders_both_slot_kinds_for_one_chunk() {
    let (_tmp, _db_path, mut db, view) = seed();

    // Add a second grid row bound to a picker slot: the seeded `main`
    // slot is already the Table slot, so this one is Text.
    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let text_slot = page_setup::create_slot(
            tx.conn(),
            view,
            "reading",
            SlotKind::Text,
            page_setup::SlotFlags::default(),
            "text",
            None,
        )?;
        let new_row = page_setup::add_row_below(tx.conn(), view, 0)?;
        let item = page_setup::list_grid_items(tx.conn(), view)?
            .into_iter()
            .find(|it| it.row_index == new_row)
            .expect("the new row has an item")
            .id;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(text_slot))?;
        Ok(())
    })
    .expect("add text slot");

    let html = db.render_html_for_chunk(view, 0).expect("render");

    // The Table slot's painted output…
    assert!(html.contains("datei-table-row-verse"), "table slot painted: {html}");
    assert!(html.contains(BLATT_5));
    // …and the Text slot's picker render, in the same page, against the
    // same chunk. The picker path reopens structural ancestors, which
    // the allowlist path never emits — so their presence is the proof
    // that both pipelines ran.
    assert!(html.contains("tei-body"), "text slot rendered its picker subtree: {html}");
    assert!(
        html.contains("datei-slot-reading"),
        "the text slot stamped its marker class: {html}"
    );
    // Two grid cells, one per slot, in two grid rows. (The class token
    // itself appears twice per cell — `datei-grid-cell` plus the
    // positional `datei-grid-cell-rN-cM` — so count the positional one.)
    assert!(html.contains("datei-grid-cell-r1-c1"), "{html}");
    assert!(html.contains("datei-grid-cell-r2-c1"), "{html}");
    assert_eq!(html.matches("datei-grid-cell-r").count(), 2, "{html}");
}

/// PRD §8 item 10: the presenter renders the scenario byte-identically
/// to the configurator, because both drive the one `&Connection` seam.
#[tokio::test]
async fn the_presenter_renders_the_scenario_byte_identically() {
    let (_tmp, db_path, db, view) = seed();

    let admin_html = db.render_html_for_chunk(view, 0).expect("render via IrDb");
    // Commit + checkpoint + drop the writer before the read-only pool
    // opens, or it would not observe the writes under WAL.
    db.close().expect("close writer");

    let ro = ReadModel::open(&db_path, JournalMode::Wal).await.expect("open ReadModel");
    let serve_html = ro
        .with_read_conn(move |conn| render_html_for_chunk(&datei_web::ReadHandle::new(conn), view, 0))
        .await
        .expect("render via ReadModel");

    assert_eq!(
        admin_html, serve_html,
        "the worked example must render byte-identically on both surfaces"
    );
    assert!(
        admin_html.contains(BLATT_5) && admin_html.contains("datei-table-row-divider"),
        "guard against a trivially-equal empty render: {admin_html}"
    );
}

/// A condition reading `param(…)` evaluates against the request's query
/// map on either surface — the plumbing that makes a parameterised view
/// behave the same for a reader as in the preview.
#[tokio::test]
async fn a_param_guarded_row_honours_the_request_on_both_surfaces() {
    let (_tmp, db_path, mut db, view) = seed();

    // Gate the divider on a query parameter.
    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let table = dt_tables::list_tables(tx.conn(), view)?
            .into_iter()
            .find(|t| t.name == "painted")
            .expect("table");
        let mut def = worked_example();
        def.rows[2].condition = r#"matches(node.id, "\\.30$") && param("dividers") == "on""#.into();
        dt_tables::save_definition(tx.conn(), table.id, &def)
    })
    .expect("re-save with a param guard");

    let params =
        RequestParams::from_query_map(&std::collections::HashMap::from([("dividers".to_string(), "on".to_string())]));
    let on = db
        .render_html_for_chunk_with_variants(view, 0, &[], &HighlightSpec::default(), &params)
        .expect("render with the param on");
    let off = db
        .render_html_for_chunk_with_variants(view, 0, &[], &HighlightSpec::default(), &RequestParams::default())
        .expect("render with the param absent");

    assert!(on.contains("datei-table-row-divider"), "param on paints: {on}");
    assert!(!off.contains("datei-table-row-divider"), "param absent suppresses: {off}");
    // Verses are unaffected either way.
    assert!(on.contains("datei-table-row-verse") && off.contains("datei-table-row-verse"));

    db.close().expect("close writer");
    let ro = ReadModel::open(&db_path, JournalMode::Wal).await.expect("open ReadModel");
    let serve_on = ro
        .with_read_conn(move |conn| {
            datei_web::viewer::render_html_for_chunk_with_variants(
                &datei_web::ReadHandle::new(conn),
                view,
                0,
                &[],
                &HighlightSpec::default(),
                &params,
            )
        })
        .await
        .expect("render via ReadModel");
    assert_eq!(on, serve_on, "a param-guarded row must resolve identically on the presenter");
}
