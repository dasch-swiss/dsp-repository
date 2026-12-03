//! A view's `whitespace.rules` reach the text an `ElementText` label part
//! and sort key read; a Table link value built from a `node` part keeps the
//! element's text as stored.

use datei_store_build::config::{ChunkSortPreset, Direction, LabelGenerator, LabelPart, Occurrence, SortKey, Target};
use datei_store_build::ir::materialise::{materialise_chunk_labels_in_conn, materialise_chunk_orders_in_conn};
use datei_store_build::ir::route::{list_route_map_for_conn, rebuild_route_map_in_conn};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{chunk_labels, chunk_orders, config_doc, view_spec, IrDb, ViewId};
use rusqlite::Connection;
use tempfile::TempDir;

const RULES: &str = r#"[{"after":"tei-w"}]"#;

/// A preamble chunk and two `<pb>` chunks, each holding one `<head>`.
fn two_heads(first: &str, second: &str) -> String {
    format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<pb n="1"/>
<div>{first}<p>body</p></div>
<pb n="2"/>
<div>{second}<p>body</p></div>
</body></text></TEI>"#
    )
}

fn head_text() -> LabelGenerator {
    LabelGenerator {
        parts: vec![LabelPart::ElementText { target: head_target(), regex: None }],
        ..Default::default()
    }
}

fn head_target() -> Target {
    Target::ElementByOccurrence { name: "head".into(), occurrence: Occurrence::First }
}

struct Built {
    dir: TempDir,
    view: ViewId,
}

impl Built {
    fn path(&self) -> std::path::PathBuf {
        self.dir.path().join(".tei-ir.sqlite")
    }
}

/// One TEI file split at `<pb>`, with the given label generator, sort
/// preset and whitespace rules; Layer B not yet materialised.
fn build(
    xml: &str,
    rules: Option<&str>,
    generator: Option<&LabelGenerator>,
    preset: Option<&ChunkSortPreset>,
) -> Built {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load");
    let view = db.ensure_view("V").expect("view");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        for (key, value) in [
            (format!("split_config.{}.mode", sf.0), "per_element"),
            (format!("split_config.{}.split_element", sf.0), "pb"),
            ("granularity.preamble_as_separate_chunk".to_string(), "true"),
        ] {
            conn.execute(
                "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)",
                rusqlite::params![view.0, key, value],
            )?;
        }
        if let Some(rules) = rules {
            view_config::set::<String>(tx, view, &ViewConfigKey::WhitespaceRules, &rules.to_string())?;
        }
        if let Some(generator) = generator {
            view_config::set(tx, view, &ViewConfigKey::ViewLabelGenerator, generator)?;
        }
        if let Some(preset) = preset {
            view_config::set(tx, view, &ViewConfigKey::ViewChunkSortPreset, preset)?;
        }
        Ok(())
    })
    .expect("configure");
    Built { dir, view }
}

/// Derive route map, labels and orders for `view` in `path`.
fn materialise(path: &std::path::Path, view: ViewId) {
    let mut conn = Connection::open(path).unwrap();
    let tx = conn.transaction().unwrap();
    rebuild_route_map_in_conn(&tx, view).unwrap();
    chunk_orders::wipe_for_view(&tx, view).unwrap();
    chunk_labels::wipe_for_view(&tx, view).unwrap();
    let spec = view_spec::materialize(&tx, view).unwrap();
    materialise_chunk_labels_in_conn(&tx, &spec).unwrap();
    materialise_chunk_orders_in_conn(&tx, &spec).unwrap();
    tx.commit().unwrap();
}

/// The labels of the chunks, in chunk (document) order.
fn labels(path: &std::path::Path, view: ViewId) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let stored = chunk_labels::read_for_view(&conn, view).unwrap();
    list_route_map_for_conn(&conn, view)
        .unwrap()
        .iter()
        .map(|c| stored[&c.root_node_id.0].clone())
        .collect()
}

fn labels_of(xml: &str, rules: Option<&str>) -> Vec<String> {
    let built = build(xml, rules, Some(&head_text()), None);
    materialise(&built.path(), built.view);
    labels(&built.path(), built.view)
}

const SEQUENCE: &str = "<head>\n  <w>Zur</w>\n  <w>Warnung.</w>\n</head>";
const MIXED: &str = "<head>Zur <hi>Warnung</hi>.</head>";

#[test]
fn a_rule_spaces_the_words_of_an_element_text_label() {
    let xml = two_heads(SEQUENCE, "<head>x</head>");
    assert_eq!(labels_of(&xml, Some(RULES))[1], "Zur Warnung.");
}

#[test]
fn without_rules_an_element_text_label_separates_words_on_separate_lines() {
    let xml = two_heads(SEQUENCE, "<head>x</head>");
    assert_eq!(labels_of(&xml, None)[1], "Zur Warnung.");
}

#[test]
fn a_label_over_mixed_content_is_the_same_with_and_without_rules() {
    let xml = two_heads(MIXED, "<head>x</head>");
    assert_eq!(labels_of(&xml, None)[1], "Zur Warnung.");
    assert_eq!(labels_of(&xml, Some(RULES))[1], "Zur Warnung.");
}

#[test]
fn a_label_separates_the_children_of_element_only_content_with_and_without_rules() {
    let xml = two_heads("<head><subst><del>Zur</del><add>Zu</add></subst></head>", "<head>x</head>");
    assert_eq!(labels_of(&xml, None)[1], "Zur Zu");
    assert_eq!(labels_of(&xml, Some(RULES))[1], "Zur Zu");
}

#[test]
fn an_element_text_label_collapses_whitespace_runs() {
    let xml = two_heads("<head>  Zur \n\n   Warnung  </head>", "<head>x</head>");
    assert_eq!(labels_of(&xml, None)[1], "Zur Warnung");
}

fn head_sort() -> ChunkSortPreset {
    ChunkSortPreset {
        keys: vec![SortKey::ElementText {
            target: head_target(),
            regex: None,
            direction: Direction::Asc,
        }],
    }
}

/// Chunk roots in `order_index` order, as their chunk (document) positions.
fn chunk_positions_by_order(path: &std::path::Path, view: ViewId) -> Vec<usize> {
    let conn = Connection::open(path).unwrap();
    let orders = chunk_orders::read_for_view(&conn, view).unwrap();
    let chunks = list_route_map_for_conn(&conn, view).unwrap();
    let mut by_order: Vec<(i64, usize)> =
        chunks.iter().enumerate().map(|(i, c)| (orders[&c.root_node_id.0], i)).collect();
    by_order.sort();
    by_order.into_iter().map(|(_, i)| i).collect()
}

fn sorted_positions(rules: Option<&str>) -> Vec<usize> {
    // Glued the second head reads "AbC" > "AbB"; spaced it reads "Ab C" < "AbB".
    let xml = two_heads("<head>AbB</head>", "<head><w>Ab</w><w>C</w></head>");
    let built = build(&xml, rules, None, Some(&head_sort()));
    materialise(&built.path(), built.view);
    chunk_positions_by_order(&built.path(), built.view)
}

#[test]
fn an_element_text_sort_key_orders_by_the_spaced_text() {
    assert_eq!(sorted_positions(Some(RULES)), vec![0, 2, 1]);
}

#[test]
fn an_element_text_sort_key_orders_by_the_stored_text_without_rules() {
    assert_eq!(sorted_positions(None), vec![0, 1, 2]);
}

#[test]
fn restoring_a_config_with_rules_materialises_spaced_labels() {
    const PROJECT_ID: &str = "demo-project";
    let xml = two_heads(SEQUENCE, "<head>x</head>");
    let built = build(&xml, Some(RULES), Some(&head_text()), None);
    let path = built.path();
    let mut db = IrDb::open(&path).unwrap();
    let doc = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .unwrap();
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .unwrap();
    let view = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), &doc.views[0].name))
        .unwrap()
        .expect("restored view");
    drop(db);

    materialise(&path, view);
    assert_eq!(labels(&path, view)[1], "Zur Warnung.");
}

#[test]
fn rules_matching_nothing_give_the_labels_of_a_view_without_rules() {
    let xml = two_heads("<head>Zur <hi>War<w>nung</w></hi> <w>und</w>\n <w>so</w>.</head>", MIXED);
    assert_eq!(labels_of(&xml, Some(r#"[{"after":"tei-zzz"}]"#)), labels_of(&xml, None));
}

#[test]
fn a_rule_selector_on_an_attribute_reaches_the_label() {
    let rules = r#"[{"after":"tei-w","unless_next":[{"selector":"tei-w[data-type=\"punct\"]"}]}]"#;
    let xml = two_heads(
        r#"<head><w>Zur</w><w>Warnung</w><w type="punct">.</w></head>"#,
        "<head>x</head>",
    );
    assert_eq!(labels_of(&xml, Some(rules))[1], "Zur Warnung.");
}
