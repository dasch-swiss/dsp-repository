//! The DaTEI Table printer's painting semantics
//! (`src/viewer/dt_printer.rs`), on a Parzival-shaped verse fixture.
//!
//! Every case here is a rule of the painter's contract:
//!
//! - **allowlist** — in-scope content no row matches is not emitted;
//! - **all-rows-fire** — every matching row fires, with no first-match-wins;
//! - **ordering** — document order, ties on one node broken by row position, and reordering rows
//!   reorders the output;
//! - **collapse** — a false cell guard emits nothing while an empty value emits an empty, present
//!   cell;
//! - **double-paint** — nested matches paint their content twice;
//! - **container** — the table container is emitted whenever the guard passes, even with no
//!   firings;
//! - **`node` part** — subtree rendering, exclusions, and a milestone's empty subtree.
//!
//! Fixtures are configured through direct IR writes (the `dt_tables`
//! CRUD inside a lifecycle tx), so the printer is exercised without any
//! HTTP surface.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::{DtTableId, SlotKind, ViewId};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb};
use tempfile::TempDir;

use crate::support::render::RenderExt;

/// Two strophes of five verses each, with a page break between them and
/// a marginalia note inside one verse — the shapes the worked example
/// needs (`<pb/>` without `@n`, verse ids `d_S.VV`, a `<note>` to
/// exclude).
const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb xml:id="d005"/>
<l xml:id="d_1.01">verse one</l>
<l xml:id="d_1.02">verse <hi rend="bold">two</hi></l>
<l xml:id="d_1.05">verse five<note type="Marginalie">a note</note></l>
<pb xml:id="d006"/>
<lg xml:id="lg_2"><l xml:id="d_2.01">verse six</l><l xml:id="d_2.05">verse ten</l></lg>
</body></text></TEI>"#;

struct Fixture {
    _tmp: TempDir,
    db: IrDb,
    view: ViewId,
    table: DtTableId,
}

/// Seed a project with the fixture, one view whose single grid cell is a
/// Table slot, and an empty table definition to fill per test.
fn seed() -> Fixture {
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
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("v").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");

    let table = db
        .with_lifecycle_tx(|tx| {
            // The default page setup is one empty full-width item; bind a
            // Table slot to it so the single grid cell paints the table.
            page_setup::seed_default(tx.conn(), view)?;
            let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
            let table = dt_tables::create_table(tx.conn(), view, "painted")?;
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
            Ok(table)
        })
        .expect("configure slot");

    Fixture { _tmp: tmp, db, view, table }
}

impl Fixture {
    fn save(&mut self, def: &DtTableDef) {
        let table = self.table;
        self.db
            .with_lifecycle_tx(|tx| dt_tables::save_definition(tx.conn(), table, def))
            .expect("save definition");
    }

    fn render(&self) -> String {
        self.db.render_html_for_chunk(self.view, 0).expect("render chunk 0")
    }
}

/// A table over the whole file (no chunk restriction), so a fixture with
/// milestone chunks still sees every verse in one render. `All` = every
/// bound TEI file (null now means "none").
fn table_def(name: &str, rows: Vec<DtRowDef>) -> DtTableDef {
    DtTableDef {
        name: name.into(),
        containment_path: None,
        file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::All.to_json(),
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: None,
        rows,
    }
}

fn row(name: &str, element: &str, condition: &str, cells: Vec<DtCellDef>) -> DtRowDef {
    DtRowDef {
        name: name.into(),
        picker_element: element.into(),
        filter_json: None,
        condition: condition.into(),
        style_json: None,
        level: None,
        cells,
    }
}

fn cell(condition: &str, value_json: Option<&str>) -> DtCellDef {
    DtCellDef {
        condition: condition.into(),
        value_json: value_json.map(String::from),
        style_json: None,
    }
}

const NODE: &str = r#"[{"type":"node"}]"#;

#[test]
fn allowlist_paints_only_matched_rows() {
    let mut f = seed();
    f.save(&table_def(
        "painted",
        vec![row("verse", "l", "true", vec![cell("true", Some(NODE))])],
    ));
    let html = f.render();

    // Every verse is painted…
    assert!(html.contains("verse one"), "matched content missing: {html}");
    assert!(html.contains("verse ten"));
    // …but nothing else in scope is: no <pb>, no <lg> wrapper, and no
    // structural ancestors (the picker path would reopen those).
    assert!(!html.contains("tei-pb"), "unmatched pb painted: {html}");
    assert!(!html.contains("tei-lg"), "unmatched lg painted: {html}");
    assert!(!html.contains("tei-body"), "ancestors painted: {html}");
}

#[test]
fn all_matching_rows_fire_and_ties_follow_row_order() {
    let mut f = seed();
    // Two rows on the same element: the verse and a divider that only
    // fires on `.05`. Row order decides which paints first on that node.
    let verse = row("verse", "l", "true", vec![cell("true", Some(NODE))]);
    let divider = row("divider", "l", r#"matches(node.id, "\\.05$")"#, vec![cell("true", None)]);

    // The ordering that matters is the *tie* on one node: verse `d_1.05`
    // matches both rows, so the row order decides which of its two
    // firings comes first. Reduce the output to the sequence of row
    // names, marking the firing that carries the tied verse's content,
    // and read off what sits next to it.
    let tied_sequence = |html: &str| -> Vec<String> {
        html.split(r#"<div class="datei-table-row datei-table-row-"#)
            .skip(1)
            .map(|chunk| {
                let name = chunk.split('"').next().unwrap_or_default().to_string();
                // Bound the firing at its own closing tag: the split
                // chunk otherwise runs into the next firing.
                let own = chunk.split("</div>").next().unwrap_or_default();
                if own.contains("verse five") {
                    format!("{name}*")
                } else {
                    name
                }
            })
            .collect()
    };

    // Verse row above the divider row: on the tied node the verse
    // firing (marked `*`) precedes the divider's.
    f.save(&table_def("painted", vec![verse.clone(), divider.clone()]));
    let verse_first = f.render();
    assert_eq!(
        tied_sequence(&verse_first),
        vec![
            "verse", "verse", "verse*", "divider", // d_1.01, d_1.02, d_1.05 ×2
            "verse", "verse", "divider", // d_2.01, d_2.05 ×2
        ],
        "verse row above ⇒ verse fires first on the tied node"
    );
    // Both rows fired on each `.05` node — no first-match-wins.
    assert_eq!(
        verse_first.matches("datei-table-row-divider").count(),
        2,
        "divider fires once per .05 verse: {verse_first}"
    );

    // Swapping the rows swaps the two firings on the tied node.
    f.save(&table_def("painted", vec![divider, verse]));
    assert_eq!(
        tied_sequence(&f.render()),
        vec![
            "verse", "verse", "divider", "verse*", //
            "verse", "divider", "verse", //
        ],
        "reordering rows must reorder the tied firings"
    );
}

#[test]
fn firings_interleave_across_elements_in_document_order() {
    let mut f = seed();
    // Rows on two elements whose nodes interleave in the document, with a
    // third row repeating the first row's element: document order governs
    // across elements, row order breaks the tie on one node.
    f.save(&table_def(
        "painted",
        vec![
            row("pb", "pb", "true", vec![cell("true", None)]),
            row("verse", "l", "true", vec![cell("true", Some(NODE))]),
            row("pbtwo", "pb", "true", vec![cell("true", None)]),
        ],
    ));
    let html = f.render();
    let sequence: Vec<&str> = html
        .split(r#"<div class="datei-table-row datei-table-row-"#)
        .skip(1)
        .map(|chunk| chunk.split('"').next().unwrap_or_default())
        .collect();
    assert_eq!(
        sequence,
        vec![
            "pb", "pbtwo", "verse", "verse", "verse", // d005, d_1.01..d_1.05
            "pb", "pbtwo", "verse", "verse", // d006, d_2.01, d_2.05
        ]
    );
}

#[test]
fn cell_guards_collapse_and_empty_values_still_paint() {
    let mut f = seed();
    f.save(&table_def(
        "painted",
        vec![row(
            "verse",
            "l",
            "true",
            vec![
                // Guard false ⇒ emits nothing at all.
                cell("false", Some(NODE)),
                // Empty value ⇒ an empty but present, stylable cell.
                cell("true", None),
                cell("true", Some(NODE)),
            ],
        )],
    ));
    let html = f.render();

    // The collapsed first cell leaves no element behind, so cell 1's
    // class never appears while cells 2 and 3 do — the definition index
    // is stable, not renumbered.
    assert!(
        !html.contains("datei-table-cell-verse-1"),
        "collapsed cell must not paint: {html}"
    );
    assert!(html.contains("datei-table-cell-verse-2"), "empty cell must paint: {html}");
    assert!(html.contains("datei-table-cell-verse-3"));
    assert!(
        html.contains(r#"<span class="datei-table-cell datei-table-cell-verse-2"></span>"#),
        "the empty cell is present and empty: {html}"
    );
}

#[test]
fn nested_matches_double_paint_by_contract() {
    let mut f = seed();
    f.save(&table_def(
        "painted",
        vec![
            row("group", "lg", "true", vec![cell("true", Some(NODE))]),
            row("verse", "l", "true", vec![cell("true", Some(NODE))]),
        ],
    ));
    let html = f.render();
    // `verse six` lives inside <lg>: painted once inside the lg firing's
    // subtree and once as its own firing.
    assert_eq!(html.matches("verse six").count(), 2, "nested match paints twice: {html}");
}

#[test]
fn the_container_is_emitted_even_with_no_firings() {
    let mut f = seed();
    // A row that matches nothing at all.
    f.save(&table_def(
        "painted",
        vec![row("nothing", "quote", "true", vec![cell("true", Some(NODE))])],
    ));
    let html = f.render();
    assert!(
        html.contains(r#"<div class="datei-table datei-table-painted">"#),
        "container present with zero firings: {html}"
    );
    assert!(!html.contains("datei-table-row-"), "no firings: {html}");
    // Case (c): guard passed, scope resolved, nothing matched → an inert
    // empty marker (whitespace-free), for inspect to reveal.
    assert!(
        html.contains(
            r#"<div class="datei-table datei-table-painted"><div class="datei-table-empty" data-table="painted"></div></div>"#
        ),
        "an empty assigned table emits a whitespace-free empty marker: {html}"
    );
}

#[test]
fn a_matched_table_emits_no_empty_marker() {
    let mut f = seed();
    f.save(&table_def(
        "painted",
        vec![row("verse", "l", "true", vec![cell("true", Some(NODE))])],
    ));
    let html = f.render();
    assert!(html.contains("datei-table-row-"), "the table painted rows: {html}");
    assert!(
        !html.contains("datei-table-empty"),
        "a table that matched must emit no empty marker: {html}"
    );
}

#[test]
fn a_false_table_guard_paints_nothing() {
    let mut f = seed();
    let mut def = table_def("painted", vec![row("verse", "l", "true", vec![cell("true", Some(NODE))])]);
    def.condition = "false".into();
    f.save(&def);
    let html = f.render();
    assert!(!html.contains("datei-table-painted"), "guard false ⇒ nothing: {html}");
    assert!(!html.contains("verse one"));
    // Case (b): a guarded-off table is deliberately "not here" — no empty
    // marker (that would be inspect noise on every guarded-off table).
    assert!(
        !html.contains("datei-table-empty"),
        "a guarded-off table emits no empty marker: {html}"
    );
}

#[test]
fn node_part_subtree_and_exclusions() {
    let mut f = seed();

    // A `node` part keeps element wrappers (and their classes).
    f.save(&table_def(
        "painted",
        vec![row("verse", "l", "true", vec![cell("true", Some(NODE))])],
    ));
    let html = f.render();
    assert!(html.contains("tei-hi"), "subtree keeps elements: {html}");
    assert!(html.contains("a note"), "note included by default: {html}");

    // `exclude` drops the whole subtree of the named element, while the
    // matched root itself still paints.
    f.save(&table_def(
        "painted",
        vec![row(
            "verse",
            "l",
            "true",
            vec![cell("true", Some(r#"[{"type":"node","exclude":["note"]}]"#))],
        )],
    ));
    let html = f.render();
    assert!(html.contains("verse five"), "root still paints: {html}");
    assert!(!html.contains("a note"), "excluded subtree dropped: {html}");
    assert!(!html.contains("tei-note"), "excluded element dropped: {html}");
}

#[test]
fn a_milestone_row_paints_its_empty_element_and_derived_label() {
    let mut f = seed();
    // The worked example's pagebreak row: `<pb>` carries no `@n`, so the
    // label derives from `xml:id` with a regex strip.
    f.save(&table_def(
        "painted",
        vec![row(
            "pagebreak",
            "pb",
            "true",
            vec![
                cell(
                    "true",
                    Some(
                        r#"[{"type":"text","value":"--- Blatt "},
                            {"type":"attribute_ref","attribute":"xml:id",
                             "regex":{"type":"sub","pattern":"^d0*","replacement":""}},
                            {"type":"text","value":" ---"}]"#,
                    ),
                ),
                cell("true", Some(NODE)),
            ],
        )],
    ));
    let html = f.render();
    assert!(
        html.contains("--- Blatt 5 ---") && html.contains("--- Blatt 6 ---"),
        "derived labels: {html}"
    );
    // A `node` part on an empty element emits the bare element.
    assert!(html.contains("tei-pb"), "milestone subtree paints: {html}");
}

/// The durable id of the one node with `xml_id`.
fn durable_id_of(f: &mut Fixture, xml_id: &str) -> String {
    f.db.with_lifecycle_tx(|tx| {
        Ok(tx
            .conn()
            .query_row("SELECT durable_id FROM nodes WHERE xml_id = ?1", [xml_id], |r| {
                r.get::<_, String>(0)
            })?)
    })
    .expect("durable id")
}

#[test]
fn a_durable_id_part_paints_the_matched_nodes_durable_id() {
    let mut f = seed();
    f.save(&table_def(
        "painted",
        vec![row(
            "verse",
            "l",
            "true",
            vec![cell(
                "true",
                Some(r#"[{"type":"durable_id"},{"type":"text","value":"|"},{"type":"durable_id","class":"did"}]"#),
            )],
        )],
    ));
    let id = durable_id_of(&mut f, "d_1.01");
    let html = f.render();
    assert!(
        html.contains(&format!(r#"{id}|<span class="did">{id}</span>"#)),
        "the node's durable id, bare and class-wrapped: {html}"
    );
}

#[test]
fn counter_numbers_firings_per_row() {
    let mut f = seed();
    f.save(&table_def(
        "painted",
        vec![row(
            "verse",
            "l",
            "true",
            vec![cell("true", Some(r#"[{"type":"counter"}]"#))],
        )],
    ));
    let html = f.render();
    // Five verses ⇒ counters 1..5 in document order.
    for n in 1..=5 {
        assert!(html.contains(&format!(">{n}</span>")), "counter {n} missing: {html}");
    }
}

#[test]
fn a_chunk_restricted_table_paints_only_the_current_chunk() {
    let mut f = seed();
    // The fixture splits on <pb>, so chunk 0 ends before the second
    // page break: a chunk-restricted table sees the first strophe only.
    let mut def = table_def("painted", vec![row("verse", "l", "true", vec![cell("true", Some(NODE))])]);
    def.restrict_to_current_chunk = true;
    f.save(&def);

    f.db.with_lifecycle_tx(|tx| {
        datei_store_build::ir::view_config::set(
            tx,
            f.view,
            &datei_store_build::ir::view_config::ViewConfigKey::SplitConfigMode {
                source_file_id: datei_store_build::ir::types::SourceFileId(1),
            },
            &"per_element".to_string(),
        )?;
        datei_store_build::ir::view_config::set(
            tx,
            f.view,
            &datei_store_build::ir::view_config::ViewConfigKey::SplitConfigSplitElement {
                source_file_id: datei_store_build::ir::types::SourceFileId(1),
            },
            &"pb".to_string(),
        )
    })
    .expect("configure split");
    f.db.rebuild_route_map(f.view).expect("route");
    f.db.materialise_layer_b_identity(f.view).expect("layer b");

    let html = f.render();
    assert!(html.contains("verse one"), "first chunk painted: {html}");
    assert!(!html.contains("verse six"), "later chunk must not leak: {html}");
}

/// Paint one `<l>` row whose only cell holds `value_json`.
fn paint_cell(value_json: &str) -> String {
    let mut f = seed();
    f.save(&table_def(
        "painted",
        vec![row("verse", "l", "true", vec![cell("true", Some(value_json))])],
    ));
    f.render()
}

#[test]
fn a_link_paints_its_text_inside_an_anchor() {
    let html = paint_cell(
        r#"[{"type":"link","href":[{"type":"text","value":"https://x.org/a?b=1&c=2"}],"text":[{"type":"text","value":"go","class":"lk"}]}]"#,
    );
    assert!(
        html.contains(
            r#"<datei-link><a href="https://x.org/a?b=1&amp;c=2"><span class="lk">go</span></a></datei-link>"#
        ),
        "{html}"
    );
}

#[test]
fn a_link_without_text_shows_its_href() {
    let html = paint_cell(r#"[{"type":"link","href":[{"type":"text","value":"https://x.org/"}]}]"#);
    assert!(
        html.contains(r#"<datei-link><a href="https://x.org/">https://x.org/</a></datei-link>"#),
        "{html}"
    );
}

#[test]
fn a_link_without_href_paints_its_text_alone() {
    let html = paint_cell(r#"[{"type":"link","text":[{"type":"text","value":"go"}]}]"#);
    assert!(html.contains("<datei-link>go</datei-link>"), "{html}");
}

#[test]
fn a_link_target_adds_rel_and_a_title_is_emitted() {
    let html = paint_cell(
        r#"[{"type":"link","href":[{"type":"text","value":"https://x.org/"}],"text":[{"type":"text","value":"go"}],"target":[{"type":"text","value":"_blank"}],"title":[{"type":"text","value":"a \"t\""}]}]"#,
    );
    assert!(
        html.contains(
            r#"<a href="https://x.org/" target="_blank" rel="noopener noreferrer" title="a &quot;t&quot;">go</a>"#
        ),
        "{html}"
    );
}

#[test]
fn a_link_href_is_built_from_text_and_attribute_parts() {
    let html = paint_cell(
        r#"[{"type":"link","href":[{"type":"text","value":"https://x.org/"},{"type":"attribute_ref","attribute":"xml:id"}],"text":[{"type":"text","value":"go"}]}]"#,
    );
    assert!(html.contains(r#"<a href="https://x.org/d_1.01">go</a>"#), "{html}");
}

#[test]
fn a_node_part_in_a_link_href_is_the_nodes_text() {
    let html = paint_cell(
        r#"[{"type":"link","href":[{"type":"text","value":"https://x.org/?q="},{"type":"node"}],"text":[{"type":"text","value":"go"}]}]"#,
    );
    assert!(html.contains(r#"<a href="https://x.org/?q=verse one">go</a>"#), "{html}");
}
