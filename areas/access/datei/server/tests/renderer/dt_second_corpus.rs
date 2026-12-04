//! Generality: a structurally different corpus, configured with the
//! same primitives (PRD §8 item 12).
//!
//! The worked example is verse — flat `<l>` elements split by `<pb/>`
//! milestones, keyed on a `@xml:id` convention. This fixture is
//! deliberately nothing like it: a nested prose `div` hierarchy with
//! `<head>`s and inline entity markup (`persName`, `placeName`,
//! `rs`), no milestones, no positional id scheme.
//!
//! What it must demonstrate is that the *configuration* carries the
//! difference and the *code* does not: no element name, attribute or
//! id convention is privileged anywhere in `src/`, so a new corpus
//! needs a new table definition and nothing else. Two layouts are
//! built here that the verse corpus would never produce — a
//! chapter listing keyed on a containment tier, and an entity
//! listing keyed on an attribute predicate — using only the
//! primitives the printer already has.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::{SlotPickerAttribute, SlotPickerAttributeOp, SplitPathSegment};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, SlotKind, ViewId};
use tempfile::TempDir;

use crate::support::render::RenderExt;

/// Prose: two nested `div` tiers, headings, and entities inline in
/// paragraphs. `<div type="chapter">` sits inside `<div type="part">`,
/// so a containment path is the only way to name one tier.
const PROSE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<div type="part" n="I">
  <head>Erster Teil</head>
  <div type="chapter" n="1">
    <head>Die Ankunft</head>
    <p>Am Morgen erreichte <persName ref="#pers_gawan">Gawan</persName> die Stadt
       <placeName ref="#plc_bearosche">Bearosche</placeName>.</p>
    <p>Dort sprach er mit <persName ref="#pers_obie">Obie</persName>.</p>
  </div>
  <div type="chapter" n="2">
    <head>Der Aufbruch</head>
    <p>Später zog <persName ref="#pers_gawan">Gawan</persName> weiter,
       begleitet von <rs type="group">seinem Gesinde</rs>.</p>
  </div>
</div>
<div type="part" n="II">
  <head>Zweiter Teil</head>
  <div type="chapter" n="3">
    <head>Die Rückkehr</head>
    <p>In <placeName ref="#plc_logrois">Logrois</placeName> endete die Reise.</p>
  </div>
</div>
</body></text></TEI>"##;

struct Fixture {
    _tmp: TempDir,
    db: IrDb,
    view: ViewId,
    table: datei_store_build::ir::DtTableId,
}

fn seed() -> Fixture {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open db");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("prose.xml").unwrap(),
            "prose.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, PROSE, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("prose").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");

    let table = db
        .with_lifecycle_tx(|tx| {
            page_setup::seed_default(tx.conn(), view)?;
            let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
            let table = dt_tables::create_table(tx.conn(), view, "prose")?;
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

fn eq(attr: &str, value: &str) -> SlotPickerAttribute {
    SlotPickerAttribute {
        attr: attr.into(),
        op: SlotPickerAttributeOp::Eq,
        value: Some(value.into()),
    }
}

fn segment(name: &str, attributes: Vec<SlotPickerAttribute>) -> SplitPathSegment {
    SplitPathSegment { name: name.into(), attributes }
}

fn table(name: &str, path: Option<Vec<SplitPathSegment>>, rows: Vec<DtRowDef>) -> DtTableDef {
    DtTableDef {
        name: name.into(),
        containment_path: path.map(|p| serde_json::to_string(&p).expect("path serialises")),
        // All bound TEI files (null now means "none").
        file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::All.to_json(),
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: None,
        rows,
    }
}

fn row(name: &str, element: &str, filter: Option<&str>, cells: Vec<DtCellDef>) -> DtRowDef {
    DtRowDef {
        name: name.into(),
        picker_element: element.into(),
        filter_json: filter.map(String::from),
        condition: "true".into(),
        style_json: None,
        level: None,
        cells,
    }
}

fn cell(value_json: &str) -> DtCellDef {
    DtCellDef {
        condition: "true".into(),
        value_json: Some(value_json.into()),
        style_json: None,
    }
}

/// A chapter listing: rows keyed on a **containment tier**, each matched
/// heading painted whole. The verse corpus has no tiers at all — this
/// layout is only reachable through the containment path, and it needs no
/// new primitive.
#[test]
fn a_prose_hierarchy_lists_one_containment_tier() {
    let mut f = seed();
    f.save(&table(
        "prose",
        // `text > body > div[type=part] > div[type=chapter]`: the inner
        // tier only. A bare `div` row would match both tiers.
        Some(vec![
            segment("text", vec![]),
            segment("body", vec![]),
            segment("div", vec![eq("type", "part")]),
            segment("div", vec![eq("type", "chapter")]),
        ]),
        vec![row("chapter", "head", None, vec![cell(r#"[{"type":"node"}]"#)])],
    ));
    let html = f.render();

    // Every chapter heading, and only chapter headings: the part-level
    // heads sit outside the scope tier.
    for chapter in ["Die Ankunft", "Der Aufbruch", "Die Rückkehr"] {
        assert!(html.contains(chapter), "missing chapter head: {html}");
    }
    for part in ["Erster Teil", "Zweiter Teil"] {
        assert!(!html.contains(part), "a part-level head is outside the chapter tier: {html}");
    }
    // Allowlist holds on prose exactly as on verse: no paragraphs, no
    // entities, no structural wrappers.
    assert!(!html.contains("tei-p"), "unmatched prose painted: {html}");
    assert!(!html.contains("tei-persname"), "unmatched entity painted: {html}");
    // The matched `head` is painted whole (subtree), wrapper and all.
    assert!(html.contains("tei-head"), "the matched head element is painted whole: {html}");
}

/// An entity listing: three rows on three different inline elements,
/// one of them narrowed by an attribute predicate. Nothing about
/// `persName`/`placeName`/`rs` exists in the code — they arrive purely
/// as configuration, the same way `l` and `pb` do for the verse
/// corpus.
#[test]
fn entity_markup_is_addressable_with_the_same_primitives() {
    let mut f = seed();
    f.save(&table(
        "prose",
        None,
        vec![
            row(
                "person",
                "persName",
                None,
                vec![cell(
                    r#"[{"type":"text","value":"person: "},
                        {"type":"attribute_ref","attribute":"ref",
                         "regex":{"type":"sub","pattern":"^#pers_","replacement":""}}]"#,
                )],
            ),
            row(
                "place",
                "placeName",
                None,
                vec![cell(
                    r#"[{"type":"text","value":"place: "},
                        {"type":"attribute_ref","attribute":"ref",
                         "regex":{"type":"sub","pattern":"^#plc_","replacement":""}}]"#,
                )],
            ),
            // An attribute predicate on a generic element — the same
            // filter shape the verse corpus uses on `@xml:id`.
            row(
                "group",
                "rs",
                Some(r#"[{"attr":"type","op":"eq","value":"group"}]"#),
                vec![cell(r#"[{"type":"node"}]"#)],
            ),
        ],
    ));
    let html = f.render();

    // Labels derived from `@ref` by regex, as the verse corpus derives
    // a Blatt number from `@xml:id`.
    assert!(html.contains("person: gawan"), "derived person: {html}");
    assert!(html.contains("person: obie"));
    assert!(html.contains("place: bearosche"), "derived place: {html}");
    assert!(html.contains("place: logrois"));
    assert!(html.contains("seinem Gesinde"), "filtered rs: {html}");

    // Document order across three different element rows: Gawan and
    // Bearosche come from the first paragraph, Obie from the second.
    let gawan = html.find("person: gawan").expect("gawan");
    let bearosche = html.find("place: bearosche").expect("bearosche");
    let obie = html.find("person: obie").expect("obie");
    assert!(
        gawan < bearosche && bearosche < obie,
        "rows interleave in document order, not row order: {html}"
    );

    // `persName` appears twice for Gawan in the source (chapters 1 and
    // 2), so the row fires once per occurrence.
    assert_eq!(html.matches("person: gawan").count(), 2, "one firing per occurrence: {html}");
}

/// The generality claim in its strongest form: the same definition
/// shape that paints verse paints prose. Nothing in `src/` names an
/// element, attribute or id convention of either corpus.
#[test]
fn no_source_file_privileges_either_corpus() {
    // The modules that own the pipeline: scope resolution, the three
    // expression kinds, and the printer. `css_writer` is deliberately
    // absent — it owns the ODD→CSS translation too, where TEI element
    // names are its subject matter rather than a privileged case.
    const SOURCES: &[&str] = &[
        "src/viewer/dt_printer.rs",
        "src/ir/dt_scope.rs",
        "src/ir/dt_tables.rs",
        "src/processing/dt_filter.rs",
        "src/processing/dt_condition.rs",
        "src/processing/dt_value.rs",
    ];
    // Corpus vocabulary: verse-side and prose-side alike.
    const CORPUS_TOKENS: &[&str] = &[
        "persName",
        "placeName",
        "\"lg\"",
        "\"pb\"",
        "d_1.",
        "Blatt",
        "chapter",
        "dreissiger",
    ];

    for (path, src) in SOURCES.iter().flat_map(|rel| datei_core_testing::engine_source::parts(rel)) {
        // Behaviour only: doc comments naming an element in an example
        // are documentation, and a `#[cfg(test)]` module's fixtures are
        // fixtures.
        let code = src.split("#[cfg(test)]").next().unwrap_or(&src);
        let code: String = code
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for token in CORPUS_TOKENS {
            assert!(
                !code.contains(token),
                "{path} names the corpus token {token:?} in code — no element, \
                 attribute or id convention may be privileged"
            );
        }
    }
}
