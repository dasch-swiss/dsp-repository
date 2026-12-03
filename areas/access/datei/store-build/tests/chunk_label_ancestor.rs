//! A chunk label or sort key can read an ancestor of the node its first page
//! opens at: the split element, the first boundary for the unit that merges
//! the preamble, the container node of a container view.

use datei_store_build::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};
use datei_store_build::ir::route::rebuild_route_map_in_conn;
use datei_store_build::ir::types::{SourceFileId, ViewId};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, chunk_orders, view_spec, IrDb, LifecycleTx};
use tempfile::TempDir;

const BOOK: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><head>Gesamt</head><group>
<text><head>Erster</head><body><div><p>Vorwort</p><pb n="1"/><p>a</p><pb n="2"/><p>b</p></div></body></text>
<text><head>Zweiter</head><body><div><pb n="1"/><p>c</p></div></body></text>
</group></text></TEI>"#;

const HEAD_OF_TEXT: &str = r#"{"type":"ancestor","name":"text","occurrence":{"type":"first"},"then":{"name":"head","occurrence":{"type":"first"}}}"#;

/// Labels in `chunk_idx` order and each chunk's `order_index`, for the
/// document `xml` split at `<pb>` and then configured by `configure`.
fn run_doc(
    xml: &str,
    configure: impl FnOnce(&mut LifecycleTx<'_>, ViewId, SourceFileId),
    label: &str,
    sort: Option<&str>,
) -> (Vec<String>, Vec<i64>) {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("b.xml").unwrap(),
            "b.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("B").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    let generator: datei_store_build::config::LabelGenerator = serde_json::from_str(label).expect("generator parses");
    let preset: Option<datei_store_build::config::ChunkSortPreset> =
        sort.map(|s| serde_json::from_str(s).expect("preset parses"));
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"split".into())?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
            &"pb".to_string(),
        )?;
        configure(tx, view, sf);
        view_config::set(tx, view, &ViewConfigKey::ViewLabelGenerator, &generator)?;
        if let Some(preset) = &preset {
            view_config::set(tx, view, &ViewConfigKey::ViewChunkSortPreset, preset)?;
        }
        rebuild_route_map_in_conn(tx.conn(), view)?;
        let spec = view_spec::materialize(tx.conn(), view)?;
        materialise_chunk_labels_in_conn(tx.conn(), &spec)?;
        materialise_chunk_orders_in_conn(tx.conn(), &spec)?;
        let chunks = datei_store_build::ir::route::list_route_map_for_conn(tx.conn(), view)?;
        let labels = chunk_labels::read_for_view(tx.conn(), view)?;
        let orders = chunk_orders::read_for_view(tx.conn(), view)?;
        Ok((
            chunks.iter().map(|c| labels[&c.root_node_id.0].clone()).collect(),
            chunks.iter().map(|c| orders[&c.root_node_id.0]).collect(),
        ))
    })
    .expect("run")
}

/// [`run_doc`] over [`BOOK`].
fn run(
    configure: impl FnOnce(&mut LifecycleTx<'_>, ViewId),
    label: &str,
    sort: Option<&str>,
) -> (Vec<String>, Vec<i64>) {
    run_doc(BOOK, |tx, view, _| configure(tx, view), label, sort)
}

fn label_with_page() -> String {
    format!(
        r#"{{"parts":[{{"type":"element_text","target":{HEAD_OF_TEXT}}},{{"type":"text","value":" · S. "}},{{"type":"attribute_ref","target":{{"type":"element_by_occurrence","name":"pb","occurrence":{{"type":"first"}}}},"attribute":"n"}}]}}"#
    )
}

#[test]
fn every_unit_reads_the_ancestors_of_its_first_page() {
    let (labels, _) = run(|_, _| {}, &label_with_page(), None);
    assert_eq!(labels, ["Erster · S. 1", "Erster · S. 2", "Zweiter · S. 1"]);
}

#[test]
fn a_preamble_unit_of_its_own_reads_ancestors_from_no_node() {
    let generator = format!(
        r#"{{"parts":[{{"type":"text","value":"<"}},{{"type":"element_text","target":{HEAD_OF_TEXT}}},{{"type":"text","value":">"}}]}}"#
    );
    let (labels, _) = run(
        |tx, view| {
            view_config::set(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true).unwrap();
        },
        &generator,
        None,
    );
    assert_eq!(labels, ["<>", "<Erster>", "<Erster>", "<Zweiter>"]);
}

#[test]
fn a_container_unit_reads_the_ancestors_of_its_container() {
    let generator = format!(r#"{{"parts":[{{"type":"element_text","target":{HEAD_OF_TEXT}}}]}}"#);
    let (labels, _) = run(
        |tx, view| {
            view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"container".into()).unwrap();
            view_config::set::<String>(tx, view, &ViewConfigKey::ContainerElement, &"div".into()).unwrap();
        },
        &generator,
        None,
    );
    assert_eq!(labels, ["Erster", "Zweiter"]);
}

#[test]
fn a_sort_key_reads_the_ancestors_of_the_first_page() {
    let sort = format!(r#"{{"keys":[{{"type":"element_text","target":{HEAD_OF_TEXT},"direction":"desc"}}]}}"#);
    let (_, orders) = run(|_, _| {}, &label_with_page(), Some(&sort));
    assert_eq!(orders, [1, 2, 0]);
}

fn ancestor_part(name: &str, occurrence: &str, then: Option<(&str, &str)>) -> String {
    let then = then
        .map(|(n, o)| format!(r#","then":{{"name":"{n}","occurrence":{{"type":"{o}"}}}}"#))
        .unwrap_or_default();
    format!(r#"{{"type":"ancestor","name":"{name}","occurrence":{{"type":"{occurrence}"}}{then}}}"#)
}

fn attr_part(target: &str, attribute: &str) -> String {
    format!(r#"{{"type":"attribute_ref","target":{target},"attribute":"{attribute}"}}"#)
}

fn text_part(target: &str) -> String {
    format!(r#"{{"type":"element_text","target":{target}}}"#)
}

fn literal(value: &str) -> String {
    format!(r#"{{"type":"text","value":"{value}"}}"#)
}

fn generator(parts: &[String]) -> String {
    format!(r#"{{"parts":[{}]}}"#, parts.join(","))
}

fn set_path(tx: &mut LifecycleTx<'_>, view: ViewId, sf: SourceFileId, path: &str) {
    view_config::set::<String>(
        tx,
        view,
        &ViewConfigKey::SplitConfigSplitPath { source_file_id: sf },
        &path.to_string(),
    )
    .unwrap();
}

const BOOKS: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><head>T</head><body>
<div type="book" n="1"><head>Buch 1</head><div type="chapter"><p>a</p></div><div type="appendix"><p>x</p></div></div>
<div type="book" n="2"><head>Buch 2</head><div type="chapter"><p>b</p></div></div>
</body></text></TEI>"#;

fn book_label() -> String {
    generator(&[
        attr_part(&ancestor_part("div", "first", None), "n"),
        literal(" "),
        text_part(&ancestor_part("div", "first", Some(("head", "first")))),
    ])
}

#[test]
fn a_structural_split_reads_the_ancestors_of_each_boundary() {
    let path = r#"[{"name":"text"},{"name":"body"},{"name":"div"},{"name":"div"}]"#;
    let (labels, _) = run_doc(BOOKS, |tx, view, sf| set_path(tx, view, sf, path), &book_label(), None);
    assert_eq!(labels, ["1 Buch 1", "1 Buch 1", "2 Buch 2"]);
}

#[test]
fn a_split_with_an_attribute_filter_reads_the_ancestors_of_the_matching_boundaries() {
    let path = r#"[{"name":"text"},{"name":"body"},{"name":"div","attributes":[{"attr":"type","op":"eq","value":"book"}]},{"name":"div","attributes":[{"attr":"type","op":"eq","value":"chapter"}]}]"#;
    let (labels, _) = run_doc(BOOKS, |tx, view, sf| set_path(tx, view, sf, path), &book_label(), None);
    assert_eq!(labels, ["1 Buch 1", "2 Buch 2"]);
}

#[test]
fn a_milestone_split_with_an_attribute_filter_starts_the_merged_preamble_unit_at_the_first_match() {
    let doc = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text n="t"><body>
<div n="a"><pb n="x"/></div><div n="b"><pb n="1" type="p"/></div></body></text></TEI>"#;
    let label = generator(&[attr_part(&ancestor_part("div", "first", None), "n")]);
    let (labels, _) = run_doc(
        doc,
        |tx, view, sf| {
            view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::SplitConfigSplitElementAttributes { source_file_id: sf },
                &r#"[{"attr":"type","op":"eq","value":"p"}]"#.to_string(),
            )
            .unwrap();
        },
        &label,
        None,
    );
    assert_eq!(labels, ["b"]);
}

#[test]
fn a_file_without_boundaries_has_one_unit_with_an_empty_ancestor_part() {
    let doc = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><head>T</head><body><p>x</p></body></text></TEI>"#;
    let label = generator(&[
        literal("<"),
        text_part(&ancestor_part("text", "first", Some(("head", "first")))),
        literal(">"),
    ]);
    let (labels, _) = run_doc(doc, |_, _, _| {}, &label, None);
    assert_eq!(labels, ["<>"]);
}

#[test]
fn a_file_split_per_file_is_one_unit_with_an_empty_ancestor_part() {
    let label = generator(&[
        literal("<"),
        text_part(&ancestor_part("text", "first", Some(("head", "first")))),
        literal(">"),
    ]);
    let (labels, _) = run_doc(
        BOOK,
        |tx, view, sf| {
            view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::SplitConfigMode { source_file_id: sf },
                &"per_file".to_string(),
            )
            .unwrap();
        },
        &label,
        None,
    );
    assert_eq!(labels, ["<>"]);
}

const NESTED: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text n="outer"><body>
<div n="d1" type="a"><div n="d2" type="b"><pb n="1"/><p>x</p><pb n="2"/></div></div></body></text></TEI>"#;

#[test]
fn attribute_refs_pick_among_real_nested_ancestors() {
    let div = |occ: &str| attr_part(&ancestor_part("div", occ, None), "n");
    let nth2 = attr_part(r#"{"type":"ancestor","name":"div","occurrence":{"type":"nth","index":2}}"#, "n");
    let nth3 = attr_part(r#"{"type":"ancestor","name":"div","occurrence":{"type":"nth","index":3}}"#, "n");
    let specific = attr_part(
        r#"{"type":"ancestor","name":"div","occurrence":{"type":"specific","filter":[{"attr":"type","op":"eq","value":"a"}]}}"#,
        "n",
    );
    let inside = attr_part(&ancestor_part("div", "last", Some(("pb", "first"))), "n");
    let label = generator(&[
        div("first"),
        literal("|"),
        div("last"),
        literal("|"),
        nth2,
        literal("|"),
        nth3,
        literal("|"),
        specific,
        literal("|"),
        inside,
    ]);
    let (labels, _) = run_doc(NESTED, |_, _, _| {}, &label, None);
    assert_eq!(labels, ["d2|d1|d1||d1|1", "d2|d1|d1||d1|1"]);
}

const BIBLS: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>
<listBibl><biblStruct n="s1">Eins</biblStruct><pb n="1"/><biblStruct n="s2">Zwei</biblStruct></listBibl></body></text></TEI>"#;

#[test]
fn ancestor_and_then_names_match_the_stored_spelling_in_any_case() {
    let label = generator(&[
        attr_part(&ancestor_part("LISTBIBL", "first", Some(("biblstruct", "first"))), "n"),
        literal("|"),
        text_part(&ancestor_part("listbibl", "first", Some(("BIBLSTRUCT", "last")))),
    ]);
    let (labels, _) = run_doc(BIBLS, |_, _, _| {}, &label, None);
    assert_eq!(labels, ["s1|Zwei"]);
}

#[test]
fn one_view_reads_different_then_elements_for_the_label_and_the_sort_key() {
    let label = generator(&[text_part(&ancestor_part("text", "first", Some(("head", "first"))))]);
    let sort = format!(
        r#"{{"keys":[{{"type":"element_text","target":{},"direction":"desc"}}]}}"#,
        ancestor_part("text", "first", Some(("p", "last")))
    );
    let (labels, orders) = run(|_, _| {}, &label, Some(&sort));
    assert_eq!(labels, ["Erster", "Erster", "Zweiter"]);
    assert_eq!(orders, [1, 2, 0]);
}
