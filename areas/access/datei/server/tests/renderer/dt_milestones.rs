//! Milestones in DaTEI tables.
//!
//! A `Node` cell paints its matched element's subtree with milestone
//! propagation, as a text slot does: seeded from the last occurrence of
//! each kind strictly before the node, in its file, and replaced by an
//! occurrence inside the node for what follows it. A `milestone` value
//! part prints one attribute of the last occurrence of one kind before
//! the node, and `milestone(…)` in a row or cell condition reads the
//! same. In every chunking.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use tempfile::TempDir;

use crate::support::render::RenderExt;

// A verse before any page turn; then a page turn before the first
// chapter, one between the verses of a chapter, one inside the second
// verse, and one between the chapters.
const BOOK: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<ab xml:id="v0">zero</ab>
<pb n="11"/>
<div type="chapter" xml:id="c1"><ab xml:id="v1">first</ab>
<pb n="12"/>
<ab xml:id="v2"><hi xml:id="h1" rend="i">before</hi><pb n="13"/><hi xml:id="h2" rend="b i">after</hi></ab></div>
<pb n="14"/>
<div type="chapter" xml:id="c2"><ab xml:id="v3">third</ab></div>
</body></text></TEI>"##;

/// A verse row painting `value_json`, under `condition`.
fn verse_row(condition: &str, value_json: &str) -> DtRowDef {
    DtRowDef {
        name: "verse".into(),
        picker_element: "ab".into(),
        filter_json: None,
        condition: condition.into(),
        style_json: None,
        level: None,
        cells: vec![DtCellDef {
            condition: "true".into(),
            value_json: Some(value_json.into()),
            style_json: None,
        }],
    }
}

struct Fixture {
    db: IrDb,
    view: ViewId,
    _tmp: TempDir,
}

/// A view over [`BOOK`] with the given chunking, `<pb>` propagating
/// `@n`, and one grid cell holding a table that paints every `<ab>`.
fn fixture(chunking: &str, restrict_to_current_chunk: bool) -> Fixture {
    fixture_with(chunking, restrict_to_current_chunk, verse_row("true", r#"[{"type":"node"}]"#))
}

/// As [`fixture`], with the table's one row given.
fn fixture_with(chunking: &str, restrict_to_current_chunk: bool, row: DtRowDef) -> Fixture {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("book.xml").unwrap(),
            "book.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, BOOK, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set(tx, view, &ViewConfigKey::ViewChunking, &chunking.to_string())?;
        if chunking == "container" {
            view_config::set(tx, view, &ViewConfigKey::ContainerElement, &"div".to_string())?;
        }
        view_config::set(
            tx,
            view,
            &ViewConfigKey::MilestonePropMode { kind: "pb".into() },
            &"all".to_string(),
        )?;
        page_setup::seed_default(tx.conn(), view)?;
        let table = dt_tables::create_table(tx.conn(), view, "verses")?;
        dt_tables::save_definition(
            tx.conn(),
            table,
            &DtTableDef {
                name: "verses".into(),
                containment_path: None,
                file_ids_json: DtFileSelection::All.to_json(),
                restrict_to_current_chunk,
                condition: "true".into(),
                style_json: None,
                rows: vec![row],
            },
        )?;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "table",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "",
            None,
        )?;
        page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
        let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    Fixture { db, view, _tmp: tmp }
}

impl Fixture {
    fn render(&self, idx: usize) -> String {
        self.db.render_html_for_chunk(self.view, idx).unwrap()
    }
}

/// The page an element's open tag carries, from its `data-xml-id`.
fn page_of(html: &str, xml_id: &str) -> Option<String> {
    let at = html.find(&format!("data-xml-id=\"{xml_id}\""))?;
    let open = html[..at].rfind('<')?;
    let close = at + html[at..].find('>')?;
    let tag = &html[open..close];
    let from = tag.find("data-ms-pb-n=\"")? + "data-ms-pb-n=\"".len();
    Some(tag[from..from + tag[from..].find('"')?].to_string())
}

#[test]
fn a_verse_carries_the_page_it_starts_on() {
    let html = fixture("split", false).render(0);
    assert_eq!(page_of(&html, "v1").as_deref(), Some("11"), "{html}");
    assert_eq!(page_of(&html, "v2").as_deref(), Some("12"), "{html}");
}

#[test]
fn a_page_turn_inside_a_verse_replaces_the_page_for_what_follows() {
    let html = fixture("split", false).render(0);
    assert_eq!(page_of(&html, "h1").as_deref(), Some("12"), "{html}");
    assert_eq!(page_of(&html, "h2").as_deref(), Some("13"), "{html}");
    // …and a page turn between the chapters reaches the next verse.
    assert_eq!(page_of(&html, "v3").as_deref(), Some("14"), "{html}");
}

#[test]
fn a_container_chunk_s_table_is_seeded_from_before_the_chunk() {
    let f = fixture("container", true);
    let c2 = f.render(1);
    assert!(!c2.contains("data-xml-id=\"v1\""), "restricted to the chunk: {c2}");
    assert_eq!(page_of(&c2, "v3").as_deref(), Some("14"), "{c2}");
}

#[test]
fn a_view_with_no_chunking_stamps_its_table_too() {
    let html = fixture("none", false).render(0);
    for (id, page) in [("v1", "11"), ("v2", "12"), ("h2", "13"), ("v3", "14")] {
        assert_eq!(page_of(&html, id).as_deref(), Some(page), "{id}: {html}");
    }
}

/// The milestone element itself never carries `data-ms-*`, in a table
/// as anywhere else.
#[test]
fn a_milestone_inside_a_painted_node_stays_unstamped() {
    let html = fixture("split", false).render(0);
    let pb = html.find("data-n=\"13\"").expect("the inner <pb> paints");
    let open = html[..pb].rfind('<').unwrap();
    let tag = &html[open..open + html[open..].find('>').unwrap()];
    assert!(tag.starts_with("<tei-pb"), "{tag}");
    assert!(!tag.contains("data-ms-"), "{tag}");
}

/// A verse before any page turn carries no page.
#[test]
fn a_verse_before_any_page_turn_carries_none() {
    let html = fixture("split", false).render(0);
    assert_eq!(page_of(&html, "v0"), None, "{html}");
}

/// The printed pages of the table's rows, in firing order.
fn printed(html: &str) -> Vec<String> {
    html.split("<span class=\"datei-table-cell datei-table-cell-verse-1\">")
        .skip(1)
        .map(|rest| rest[..rest.find("</span>").unwrap()].to_string())
        .collect()
}

/// The page a verse starts on: the last `<pb>` strictly before it — a
/// page turn inside the verse is the stamping's business, not this
/// part's. A verse no page turn precedes prints nothing.
#[test]
fn the_milestone_part_prints_the_page_a_verse_starts_on() {
    for (chunking, restrict) in [("split", false), ("none", false)] {
        let f = fixture_with(
            chunking,
            restrict,
            verse_row("true", r#"[{"type":"milestone","kind":"pb","attribute":"n"}]"#),
        );
        assert_eq!(printed(&f.render(0)), ["", "11", "12", "14"], "{chunking}");
    }
}

/// A milestone part inside a link is registered and read like one
/// outside it.
#[test]
fn a_milestone_part_inside_a_link_prints_its_value() {
    let f = fixture_with(
        "split",
        false,
        verse_row(
            "true",
            r##"[{"type":"link","href":[{"type":"text","value":"#p"}],"text":[{"type":"milestone","kind":"pb","attribute":"n"}]}]"##,
        ),
    );
    let html = f.render(0);
    assert!(
        html.contains(r##"<datei-link><a href="#p">11</a></datei-link>"##),
        "the page inside the link text: {html}"
    );
}

/// In a container view, the chunk's verse is looked up from before the
/// chunk: the page turn between the chapters.
#[test]
fn the_milestone_part_reaches_before_a_container_chunk() {
    let f = fixture_with(
        "container",
        true,
        verse_row("true", r#"[{"type":"milestone","kind":"pb","attribute":"n"}]"#),
    );
    assert_eq!(printed(&f.render(1)), ["14"]);
}

/// A row condition reads the same lookup: only the verse starting on
/// page 12 fires.
#[test]
fn a_row_condition_reads_the_milestone_lookup() {
    let f = fixture_with(
        "split",
        false,
        verse_row(
            r#"milestone("pb", "n") == "12""#,
            r#"[{"type":"attribute_ref","attribute":"xml:id"}]"#,
        ),
    );
    assert_eq!(printed(&f.render(0)), ["v2"]);
}

/// A row condition reads the relatives of its node: a descendant
/// token, a descendant value, and an ancestor value each keep only the
/// verses that have them. The element name matches whatever its case.
#[test]
fn a_row_condition_reads_the_nodes_relatives() {
    for (condition, expected) in [
        (r#"hasDescendantToken("node", "hi", "rend", "b")"#, vec!["v2"]),
        (r#"hasDescendantToken("node", "HI", "rend", "b")"#, vec!["v2"]),
        (r#"hasDescendant("node", "hi", "rend", "i")"#, vec!["v2"]),
        (r#"hasAncestor("node", "div", "type", "chapter")"#, vec!["v1", "v2", "v3"]),
    ] {
        let f = fixture_with(
            "split",
            false,
            verse_row(condition, r#"[{"type":"attribute_ref","attribute":"xml:id"}]"#),
        );
        assert_eq!(printed(&f.render(0)), expected, "{condition}");
    }
}

/// A page row: every `<pb>`, printing its `@n`, under `condition`.
fn page_row(condition: &str) -> DtRowDef {
    DtRowDef {
        name: "page".into(),
        picker_element: "pb".into(),
        filter_json: None,
        condition: condition.into(),
        style_json: None,
        level: None,
        cells: vec![DtCellDef {
            condition: "true".into(),
            value_json: Some(r#"[{"type":"attribute_ref","attribute":"n"}]"#.into()),
            style_json: None,
        }],
    }
}

/// The first cell of every firing of `row`, in firing order.
fn cells_of(html: &str, row: &str) -> Vec<String> {
    let open = format!("<span class=\"datei-table-cell datei-table-cell-{row}-1\">");
    html.split(open.as_str())
        .skip(1)
        .map(|rest| rest[..rest.find("</span>").unwrap()].to_string())
        .collect()
}

impl Fixture {
    fn carry_in_pb(&mut self) {
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| {
                view_config::set::<bool>(tx, view, &ViewConfigKey::MilestonePropCarryIn { kind: "pb".into() }, &true)
            })
            .unwrap();
    }
}

/// With "carry in as element" on, a table narrowed to the chunk matches
/// the milestone carried into the chunk, as a text slot shows it at the
/// chunk's top — before everything the chunk holds.
#[test]
fn a_chunk_narrowed_table_fires_first_for_the_carried_in_milestone() {
    let mut f = fixture_with("container", true, page_row("true"));
    f.carry_in_pb();
    // c1 opens after page 11 and holds 12 and 13.
    assert_eq!(cells_of(&f.render(0), "page"), ["11", "12", "13"]);
    // c2 opens after the turn to page 14 between the chapters.
    assert_eq!(cells_of(&f.render(1), "page"), ["14"]);
}

/// Without it, the table matches only what the chunk holds.
#[test]
fn without_carry_in_the_table_matches_only_the_chunk() {
    let f = fixture_with("container", true, page_row("true"));
    assert_eq!(cells_of(&f.render(0), "page"), ["12", "13"]);
    assert!(cells_of(&f.render(1), "page").is_empty());
}

/// A table that ignores chunk boundaries sees every page anyway, so
/// nothing is carried in twice.
#[test]
fn a_table_ignoring_chunk_boundaries_carries_nothing_in() {
    let mut f = fixture_with("container", false, page_row("true"));
    f.carry_in_pb();
    assert_eq!(cells_of(&f.render(1), "page"), ["11", "12", "13", "14"]);
}

/// The carried milestone is matched like any other: the row's condition
/// decides whether it fires.
#[test]
fn the_carried_in_milestone_answers_to_the_row_condition() {
    let mut f = fixture_with("container", true, page_row(r#"attr("n") != "11""#));
    f.carry_in_pb();
    assert_eq!(cells_of(&f.render(0), "page"), ["12", "13"]);
}
