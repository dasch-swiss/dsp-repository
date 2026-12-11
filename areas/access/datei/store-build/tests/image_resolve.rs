//! The resolve pass of the image maps: which anchors bind which images,
//! the range each governs, and what the report names.

use datei_core_testing::ProjectBuilder;
use datei_store_build::files::{FileRole, LogicalPath, ProjectFiles};
use datei_store_build::ir::image_resolve::{AnchorEntry, ImageMapReport, RowEntry, LISTED};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{image_map, image_resolve, IrDb, SourceFileId};
use datei_store_build::odd::conflict::ConflictMap;

fn path(p: &str) -> LogicalPath {
    LogicalPath::new(p).expect("a logical path")
}

/// Registers and loads `xml` as the edition file `name`.
fn ingest(db: &mut IrDb, name: &str, xml: &str) -> SourceFileId {
    let sf = db.register_source_file(&path(name), name, ViewFileKind::Tei).expect("register");
    db.load_source_file(sf, xml, &ConflictMap::default()).expect("load");
    sf
}

/// Loads `map` (with `tables`) as the image map `images`.
fn load_map(db: &mut IrDb, map: &str, tables: &[(&str, &str)]) -> image_map::LoadReport {
    let mut project = ProjectBuilder::new();
    project
        .insert(path("map.toml"), FileRole::ImageMap, map.as_bytes().to_vec())
        .expect("insert");
    for (p, text) in tables {
        project
            .insert(path(p), FileRole::ImageTable, text.as_bytes().to_vec())
            .expect("insert");
    }
    let files = ProjectFiles::open(project.into_source()).expect("the project opens");
    db.with_lifecycle_tx(|tx| image_map::load(tx.conn(), &files, "images", &path("map.toml")))
        .expect("the map loads")
}

/// One bound image as the tables hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Bound {
    /// The anchor's `@n`.
    n: String,
    key: String,
    service_url: String,
    full_url: String,
    role: String,
    ordinal: i64,
    from: i64,
    to: i64,
    in_stream: bool,
    image_label: Option<String>,
    rule_label: Option<String>,
}

/// Every anchor, in document order, then ordinal.
fn bound(db: &IrDb) -> Vec<Bound> {
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT (SELECT value FROM attributes WHERE node_id = a.node_id AND name = 'n'), \
                    i.key, i.service_url, i.full_url, a.role, a.ordinal, a.governs_from, a.governs_to, \
                    a.stream_root IS NOT NULL, i.label, a.label \
             FROM image_anchor a JOIN image i ON i.id = a.image_id \
             ORDER BY a.source_file_id, a.governs_from, a.ordinal",
        )
        .expect("prepare");
    stmt.query_map([], |r| {
        Ok(Bound {
            n: r.get(0)?,
            key: r.get(1)?,
            service_url: r.get(2)?,
            full_url: r.get(3)?,
            role: r.get(4)?,
            ordinal: r.get(5)?,
            from: r.get(6)?,
            to: r.get(7)?,
            in_stream: r.get(8)?,
            image_label: r.get(9)?,
            rule_label: r.get(10)?,
        })
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

fn keys(db: &IrDb) -> Vec<(String, String)> {
    bound(db).into_iter().map(|b| (b.n, b.key)).collect()
}

/// `(doc_order, subtree_end)` of the element whose `@n` is `n`.
fn span(db: &IrDb, n: &str) -> (i64, i64) {
    db.conn()
        .query_row(
            "SELECT doc_order, subtree_end FROM nodes \
             WHERE id = (SELECT node_id FROM attributes WHERE name = 'n' AND value = ?1)",
            [n],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("the element")
}

/// `subtree_end` of the file's root.
fn file_end(db: &IrDb, sf: SourceFileId) -> i64 {
    db.conn()
        .query_row(
            "SELECT subtree_end FROM nodes WHERE source_file_id = ?1 AND parent_id IS NULL",
            [sf.0],
            |r| r.get(0),
        )
        .expect("the root")
}

const EMANUS: &str = r#"[[source]]
name = "emanus"
kind = "iiif_image"
iiif_version = 2
template = "https://iiif.invalid/i3f/v20/{key}"
permalink = "https://iiif.invalid/view/{key}"

[[rule]]
name = "pages"
selector = "tei-pb[data-corresp]"
key = [{ attribute = "corresp", regex = "^emanus:(\\d+)$" }]
source = "emanus"
role = "facsimile"
"#;

/// Keller's shape: `pb/@corresp="emanus:ID"`, a note with a `<pb>` of its
/// own, and a header `<pb>`.
const KELLER: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>T</title></titleStmt></fileDesc><encodingDesc><p><pb n="h" corresp="emanus:9"/>header</p></encodingDesc></teiHeader><text><body><pb n="1" corresp="emanus:101"/><p n="p1">a</p><pb n="2" corresp="emanus:102"/><p n="p2">b<note n="note"><pb n="n1" corresp="emanus:900"/>in the note</note> c</p><pb n="3" corresp="emanus:103"/><p n="p3">d</p></body></text></TEI>"#;

#[test]
fn test_resolve_keller_shape_fills_the_template_with_the_regex_group() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    let one = bound(&db).into_iter().find(|b| b.n == "1").expect("pb 1 binds");
    assert_eq!(one.service_url, "https://iiif.invalid/i3f/v20/101");
    assert_eq!(one.full_url, "https://iiif.invalid/i3f/v20/101/full/full/0/default.jpg");
    assert_eq!(one.role, "facsimile");
}

#[test]
fn test_resolve_iiif_3_full_image_is_full_max() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, &EMANUS.replace("iiif_version = 2", "iiif_version = 3"), &[]);
    assert_eq!(bound(&db)[0].full_url, "https://iiif.invalid/i3f/v20/9/full/max/0/default.jpg");
}

#[test]
fn test_resolve_milestone_runs_to_just_before_the_next_of_its_name() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    let one = bound(&db).into_iter().find(|b| b.n == "1").expect("pb 1");
    assert_eq!((one.from, one.to), (span(&db, "1").0, span(&db, "2").0 - 1));
}

#[test]
fn test_resolve_last_milestone_runs_to_the_end_of_its_file() {
    let mut db = IrDb::open_in_memory().expect("open");
    let sf = ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    let three = bound(&db).into_iter().find(|b| b.n == "3").expect("pb 3");
    assert_eq!(three.to, file_end(&db, sf));
}

#[test]
fn test_resolve_pb_in_a_note_does_not_end_the_main_range() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    let two = bound(&db).into_iter().find(|b| b.n == "2").expect("pb 2");
    assert_eq!(two.to, span(&db, "3").0 - 1, "the note's <pb> belongs to the note");
    assert!(!two.in_stream);
}

#[test]
fn test_resolve_pb_in_a_note_governs_to_the_end_of_the_note() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    let in_note = bound(&db).into_iter().find(|b| b.n == "n1").expect("the note's pb");
    assert!(in_note.in_stream);
    assert_eq!((in_note.from, in_note.to), (span(&db, "n1").0, span(&db, "note").1));
}

#[test]
fn test_resolve_header_anchor_stays_in_the_header_stream() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    let header_end: i64 = db
        .conn()
        .query_row("SELECT subtree_end FROM nodes WHERE element_name = 'teiHeader'", [], |r| {
            r.get(0)
        })
        .expect("the header");
    let in_header = bound(&db).into_iter().find(|b| b.n == "h").expect("the header's pb");
    assert!(in_header.in_stream);
    assert_eq!(in_header.to, header_end);
}

#[test]
fn test_resolve_empty_streams_make_the_file_one_stream() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    load_map(
        &mut db,
        &EMANUS.replace("role = \"facsimile\"", "role = \"facsimile\"\nstreams = []"),
        &[],
    );
    let two = bound(&db).into_iter().find(|b| b.n == "2").expect("pb 2");
    assert_eq!(two.to, span(&db, "n1").0 - 1);
}

/// Nested `<milestone>`s of one name: each runs to the next opening.
#[test]
fn test_resolve_nested_same_name_milestones_end_at_the_next_opening() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(
        &mut db,
        "m.xml",
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><div n="outer" facs="o"><p>a</p><div n="inner" facs="i"><p>b</p></div><p>c</p></div></body></text></TEI>"#,
    );
    load_map(
        &mut db,
        r#"[[source]]
name = "s"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.invalid/{key}"

[[rule]]
name = "divs"
selector = "tei-div"
key = [{ attribute = "facs" }]
source = "s"
role = "facsimile"
scope = "milestone"
"#,
        &[],
    );
    let outer = bound(&db).into_iter().find(|b| b.n == "outer").expect("outer");
    assert_eq!(outer.to, span(&db, "inner").0 - 1);
}

const PARZIVAL_MAP: &str = r#"[[source]]
name = "ubbe"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.invalid/image/{value}"
table = "pages.csv"

[[rule]]
name = "pages"
selector = "tei-pb"
key = [{ xml_id = true }]
source = "ubbe"
role = "facsimile"
label = "Page"
"#;

/// Parzival's shape: `pb/@xml:id` looked up in a table; `g002r` has no
/// row.
const PARZIVAL: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><pb n="1" xml:id="g001r"/><l>a</l><pb n="2" xml:id="g001v"/><l>b</l><pb n="3" xml:id="g002r"/><l>c</l></body></text></TEI>"#;

const PARZIVAL_TABLE: &str = "key,value,label\ng001r,uuid-1,Recto\ng001r,uuid-1a,Abklatsch\ng001v,uuid-2,\n";

#[test]
fn test_resolve_parzival_shape_looks_the_xml_id_up_in_the_table() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "g.xml", PARZIVAL);
    load_map(&mut db, PARZIVAL_MAP, &[("pages.csv", PARZIVAL_TABLE)]);
    let two = bound(&db).into_iter().find(|b| b.n == "2").expect("pb 2");
    assert_eq!(two.service_url, "https://iiif.invalid/image/uuid-2");
}

#[test]
fn test_resolve_pb_without_a_row_binds_nothing_and_ends_the_previous_range() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "g.xml", PARZIVAL);
    load_map(&mut db, PARZIVAL_MAP, &[("pages.csv", PARZIVAL_TABLE)]);
    let found = bound(&db);
    assert!(found.iter().all(|b| b.n != "3"), "{found:?}");
    let two = found.iter().find(|b| b.n == "2").expect("pb 2");
    assert_eq!(two.to, span(&db, "3").0 - 1, "pb 3's range inherits nothing");
}

#[test]
fn test_resolve_repeated_table_rows_are_companions_in_row_order() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "g.xml", PARZIVAL);
    load_map(&mut db, PARZIVAL_MAP, &[("pages.csv", PARZIVAL_TABLE)]);
    let one: Vec<(String, i64, Option<String>)> = bound(&db)
        .into_iter()
        .filter(|b| b.n == "1")
        .map(|b| (b.service_url, b.ordinal, b.image_label))
        .collect();
    assert_eq!(
        one,
        [
            ("https://iiif.invalid/image/uuid-1".to_string(), 0, Some("Recto".to_string())),
            (
                "https://iiif.invalid/image/uuid-1a".to_string(),
                1,
                Some("Abklatsch".to_string())
            ),
        ]
    );
}

#[test]
fn test_resolve_keeps_the_rule_label_beside_the_row_label() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "g.xml", PARZIVAL);
    load_map(&mut db, PARZIVAL_MAP, &[("pages.csv", PARZIVAL_TABLE)]);
    let two = bound(&db).into_iter().find(|b| b.n == "2").expect("pb 2");
    assert_eq!((two.image_label, two.rule_label.as_deref()), (None, Some("Page")));
}

#[test]
fn test_resolve_companions_from_two_rules_come_in_rule_order() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    let map = format!(
        "{EMANUS}\n[[rule]]\nname = \"spectral\"\nselector = \"tei-pb\"\nkey = [{{ text = \"ms-\" }}, {{ attribute = \"n\" }}]\nsource = \"emanus\"\nrole = \"spectral\"\n"
    );
    load_map(&mut db, &map, &[]);
    let one: Vec<(String, i64)> = bound(&db)
        .into_iter()
        .filter(|b| b.n == "1")
        .map(|b| (b.role, b.ordinal))
        .collect();
    assert_eq!(one, [("facsimile".to_string(), 0), ("spectral".to_string(), 1)]);
}

#[test]
fn test_resolve_ancestor_part_reads_the_nearest_matching_ancestor() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(
        &mut db,
        "a.xml",
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><div type="ms" n="G"><div type="ms" n="H"><pb n="1" xml:id="f1"/></div></div></body></text></TEI>"#,
    );
    load_map(
        &mut db,
        r#"[[source]]
name = "s"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.invalid/{key}"

[[rule]]
name = "pages"
selector = "tei-pb"
key = [{ ancestor = "tei-div[data-type=\"ms\"]", attribute = "n" }, { text = "_" }, { xml_id = true }]
source = "s"
role = "facsimile"
"#,
        &[],
    );
    assert_eq!(keys(&db), [("1".to_string(), "H_f1".to_string())]);
}

const FALLBACK: &str = r#"[[source]]
name = "primary"
kind = "iiif_image"
iiif_version = 3
template = "https://primary.iiif.invalid/{value}"
table = "primary.csv"

[[source]]
name = "mirror"
kind = "iiif_image"
iiif_version = 3
template = "https://mirror.iiif.invalid/{key}"

[[rule]]
name = "primary"
selector = "tei-pb"
key = [{ xml_id = true }]
source = "primary"
role = "facsimile"

[[rule]]
name = "mirror"
selector = "tei-pb"
key = [{ xml_id = true }]
source = "mirror"
role = "facsimile"
fallback = "primary"
"#;

#[test]
fn test_resolve_fallback_binds_only_where_the_rule_it_stands_in_for_binds_nothing() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "g.xml", PARZIVAL);
    load_map(&mut db, FALLBACK, &[("primary.csv", "key,value\ng001r,p1\n")]);
    let urls: Vec<(String, String)> = bound(&db).into_iter().map(|b| (b.n, b.service_url)).collect();
    assert_eq!(
        urls,
        [
            ("1".to_string(), "https://primary.iiif.invalid/p1".to_string()),
            ("2".to_string(), "https://mirror.iiif.invalid/g001v".to_string()),
            ("3".to_string(), "https://mirror.iiif.invalid/g002r".to_string()),
        ]
    );
}

#[test]
fn test_resolve_fallback_chain_skips_every_rule_before() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "g.xml", PARZIVAL);
    let chain = format!(
        "{FALLBACK}\n[[rule]]\nname = \"last\"\nselector = \"tei-pb\"\nkey = [{{ text = \"x\" }}]\nsource = \"mirror\"\nrole = \"facsimile\"\nfallback = \"mirror\"\n"
    );
    load_map(&mut db, &chain, &[("primary.csv", "key,value\ng001r,p1\n")]);
    assert!(
        bound(&db).iter().all(|b| !b.service_url.ends_with("/x")),
        "`last` stands in for `mirror`, which binds every pb"
    );
}

#[test]
fn test_resolve_map_loaded_before_the_edition_binds_at_load() {
    let mut db = IrDb::open_in_memory().expect("open");
    load_map(&mut db, EMANUS, &[]);
    ingest(&mut db, "k.xml", KELLER);
    assert_eq!(bound(&db).len(), 5);
}

#[test]
fn test_resolve_reingesting_one_file_leaves_the_other_files_rows() {
    let mut db = IrDb::open_in_memory().expect("open");
    let k = ingest(&mut db, "k.xml", KELLER);
    ingest(&mut db, "l.xml", &KELLER.replace("emanus:1", "emanus:2"));
    load_map(&mut db, EMANUS, &[]);
    let other = |db: &IrDb| -> Vec<Bound> { bound(db).into_iter().filter(|b| b.key.starts_with("20")).collect() };
    let before = other(&db);
    db.load_source_file(k, &KELLER.replace("emanus:103", "emanus:104"), &ConflictMap::default())
        .expect("reload");
    assert_eq!(other(&db), before);
    assert!(keys(&db).contains(&("3".to_string(), "104".to_string())), "{:?}", keys(&db));
}

#[test]
fn test_resolve_reingesting_removes_images_no_anchor_binds() {
    let mut db = IrDb::open_in_memory().expect("open");
    let k = ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    db.load_source_file(k, &KELLER.replace("emanus:103", "emanus:104"), &ConflictMap::default())
        .expect("reload");
    let orphans: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM image WHERE NOT EXISTS (SELECT 1 FROM image_anchor WHERE image_id = image.id)",
            [],
            |r| r.get(0),
        )
        .expect("count");
    assert_eq!(orphans, 0);
}

#[test]
fn test_resolve_same_inputs_give_identical_rows() {
    let rows = || {
        let mut db = IrDb::open_in_memory().expect("open");
        ingest(&mut db, "g.xml", PARZIVAL);
        ingest(&mut db, "k.xml", KELLER);
        load_map(
            &mut db,
            &format!(
                "{EMANUS}\n{}",
                PARZIVAL_MAP.replace("[[rule]]\nname = \"pages\"", "[[rule]]\nname = \"g-pages\"")
            ),
            &[("pages.csv", PARZIVAL_TABLE)],
        );
        let ids: Vec<(i64, String)> = db
            .conn()
            .prepare("SELECT id, service_url FROM image ORDER BY id")
            .expect("prepare")
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        (ids, bound(&db))
    };
    assert_eq!(rows(), rows());
}

#[test]
fn test_resolve_writes_nothing_to_nodes_or_attributes() {
    let count = |db: &IrDb| -> (i64, i64) {
        db.conn()
            .query_row(
                "SELECT (SELECT COUNT(*) FROM nodes), (SELECT COUNT(*) FROM attributes)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("count")
    };
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    let before = count(&db);
    load_map(&mut db, EMANUS, &[]);
    assert_eq!(count(&db), before);
}

// ===== The report =======================================================

fn report(map: &str, tables: &[(&str, &str)], xml: &str) -> ImageMapReport {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "g.xml", xml);
    load_map(&mut db, map, tables).resolve
}

fn anchor(durable_id: &str, rule: &str, value: &str) -> AnchorEntry {
    AnchorEntry {
        file: "g.xml".into(),
        durable_id: Some(durable_id.into()),
        rule: rule.into(),
        value: value.into(),
    }
}

#[test]
fn test_report_names_a_rule_that_matched_nothing() {
    let found = report(
        &PARZIVAL_MAP.replace("tei-pb", "tei-cb"),
        &[("pages.csv", PARZIVAL_TABLE)],
        PARZIVAL,
    );
    assert_eq!(found.rules_without_match.first, ["pages"]);
}

#[test]
fn test_report_names_an_anchor_whose_key_has_no_row_and_the_load_completes() {
    let found = report(PARZIVAL_MAP, &[("pages.csv", PARZIVAL_TABLE)], PARZIVAL);
    let durable = found.keys_without_row.first[0].durable_id.clone().expect("a durable id");
    assert!(durable.ends_with("g002r"), "{durable}");
    assert_eq!(found.keys_without_row.first[0].value, "g002r");
    assert_eq!(found.keys_without_row.count, 1);
}

#[test]
fn test_report_names_a_table_row_nobody_used() {
    let found = report(
        PARZIVAL_MAP,
        &[("pages.csv", &format!("{PARZIVAL_TABLE}g999r,uuid-9,\n"))],
        PARZIVAL,
    );
    assert_eq!(
        found.unused_rows.first,
        [RowEntry {
            table: "pages.csv".into(),
            line: 5,
            key: "g999r".into(),
            value: "uuid-9".into()
        }]
    );
}

#[test]
fn test_report_names_an_anchor_with_an_empty_key() {
    let found = report(
        PARZIVAL_MAP,
        &[("pages.csv", PARZIVAL_TABLE)],
        &PARZIVAL.replace(r#" xml:id="g001v""#, ""),
    );
    assert_eq!(found.empty_keys.count, 1);
    assert_eq!(found.empty_keys.first[0].rule, "pages");
}

#[test]
fn test_report_names_a_value_its_regex_did_not_match() {
    let found = report(EMANUS, &[], &KELLER.replace("emanus:102", "other:102"));
    let durable = found.regex_misses.first[0].durable_id.clone().expect("a durable id");
    assert_eq!(found.regex_misses.first, [anchor(&durable, "pages", "other:102")]);
}

#[test]
fn test_report_names_an_anchor_whose_key_is_only_dots() {
    let found = report(
        &EMANUS.replace(r#", regex = "^emanus:(\\d+)$""#, ""),
        &[],
        &KELLER.replace("emanus:102", ".."),
    );
    let durable = found.dot_keys.first[0].durable_id.clone().expect("a durable id");
    assert_eq!(found.dot_keys.first, [anchor(&durable, "pages", "..")]);
}

#[test]
fn test_report_lists_the_first_entries_and_counts_them_all() {
    let pages: String = (0..LISTED + 5).map(|i| format!(r#"<pb n="{i}" xml:id="z{i}"/>"#)).collect();
    let found = report(
        PARZIVAL_MAP,
        &[("pages.csv", PARZIVAL_TABLE)],
        &format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>{pages}</body></text></TEI>"#),
    );
    assert_eq!(
        (found.keys_without_row.first.len(), found.keys_without_row.count),
        (LISTED, LISTED + 5)
    );
}

// ===== Who clears the images ============================================

fn count(db: &IrDb, table: &str) -> i64 {
    db.conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .expect("count")
}

/// Marks the fields as built, so a clear of the built indexes shows.
fn mark_built(db: &mut IrDb) {
    db.with_lifecycle_tx(|tx| {
        tx.conn()
            .execute("INSERT INTO field_meta (id, fingerprint, built_at) VALUES (1, 'f', 'now')", [])?;
        Ok(())
    })
    .expect("mark");
}

#[test]
fn test_resolving_writes_clears_the_built_indexes() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    mark_built(&mut db);
    load_map(&mut db, EMANUS, &[]);
    assert_eq!(count(&db, "field_meta"), 0);
}

/// Loads `map` as the image map `name`.
fn load_named_map(db: &mut IrDb, name: &str, map: &str) {
    let mut project = ProjectBuilder::new();
    project
        .insert(path("named.toml"), FileRole::ImageMap, map.as_bytes().to_vec())
        .expect("insert");
    let files = ProjectFiles::open(project.into_source()).expect("the project opens");
    db.with_lifecycle_tx(|tx| image_map::load(tx.conn(), &files, name, &path("named.toml")))
        .expect("the map loads");
}

/// The main stream's facsimile anchors as `(@n, number)`, in document order.
fn numbers(db: &IrDb) -> Vec<(String, i64)> {
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT (SELECT value FROM attributes WHERE node_id = a.node_id AND name = 'n'), a.number \
             FROM image_anchor a WHERE a.role = 'facsimile' AND a.stream_root IS NULL ORDER BY a.governs_from",
        )
        .expect("prepare");
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

#[test]
fn test_anchors_are_numbered_per_role_over_every_map_and_again_when_one_is_cleared() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "keller.xml", KELLER);
    load_named_map(&mut db, "images", EMANUS);
    load_named_map(
        &mut db,
        "paragraphs",
        &EMANUS.replace("tei-pb[data-corresp]", "tei-p").replace(
            r#"key = [{ attribute = "corresp", regex = "^emanus:(\\d+)$" }]"#,
            r#"key = [{ attribute = "n" }]"#,
        ),
    );
    let n = |pairs: &[(&str, i64)]| pairs.iter().map(|(n, i)| (n.to_string(), *i)).collect::<Vec<_>>();
    assert_eq!(
        numbers(&db),
        // The header's page and the note's page count among the file's.
        n(&[("1", 2), ("p1", 3), ("2", 4), ("p2", 5), ("3", 7), ("p3", 8)])
    );
    db.with_lifecycle_tx(|tx| image_map::clear(tx.conn(), "images")).expect("clear");
    assert_eq!(numbers(&db), n(&[("p1", 1), ("p2", 2), ("p3", 3)]));
}

#[test]
fn test_clearing_a_map_removes_its_images_and_the_built_indexes() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    mark_built(&mut db);
    db.with_lifecycle_tx(|tx| image_map::clear(tx.conn(), "images")).expect("clear");
    assert_eq!(
        (count(&db, "image"), count(&db, "image_anchor"), count(&db, "field_meta")),
        (0, 0, 0)
    );
}

#[test]
fn test_the_project_wipe_removes_the_images_and_keeps_the_map() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    db.with_lifecycle_tx(|tx| datei_store_build::ir::db::wipe_project_derived_data_in_conn(tx.conn()))
        .expect("wipe");
    assert_eq!(
        (count(&db, "image"), count(&db, "image_anchor"), count(&db, "image_map")),
        (0, 0, 1)
    );
}

#[test]
fn test_deleting_a_file_removes_the_images_only_it_bound() {
    let mut db = IrDb::open_in_memory().expect("open");
    let k = ingest(&mut db, "k.xml", KELLER);
    ingest(&mut db, "l.xml", &KELLER.replace("emanus:1", "emanus:2"));
    load_map(&mut db, EMANUS, &[]);
    db.with_lifecycle_tx(|tx| datei_store_build::ir::db::delete_source_file(tx.conn(), k))
        .expect("delete");
    let keys: Vec<String> = db
        .conn()
        .prepare("SELECT key FROM image ORDER BY key")
        .expect("prepare")
        .query_map([], |r| r.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    // 9 and 900 are bound by both files' header and note pages.
    assert_eq!(keys, ["201", "202", "203", "9", "900"]);
}

#[test]
fn test_resolving_two_maps_again_keeps_the_image_ids() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "g.xml", PARZIVAL);
    ingest(&mut db, "k.xml", KELLER);
    load_map(&mut db, EMANUS, &[]);
    let mut project = ProjectBuilder::new();
    project
        .insert(path("second.toml"), FileRole::ImageMap, PARZIVAL_MAP.as_bytes().to_vec())
        .expect("insert");
    project
        .insert(path("pages.csv"), FileRole::ImageTable, PARZIVAL_TABLE.as_bytes().to_vec())
        .expect("insert");
    let files = ProjectFiles::open(project.into_source()).expect("the project opens");
    db.with_lifecycle_tx(|tx| image_map::load(tx.conn(), &files, "second", &path("second.toml")))
        .expect("the second map loads");
    let ids = |db: &mut IrDb| -> Vec<(i64, String)> {
        db.with_lifecycle_tx(|tx| image_resolve::resolve_all(tx.conn()))
            .expect("resolve");
        db.conn()
            .prepare("SELECT id, service_url FROM image ORDER BY id")
            .expect("prepare")
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows")
    };
    let first = ids(&mut db);
    assert_eq!(ids(&mut db), first);
}

#[test]
fn test_attribute_spelled_in_two_cases_is_read_deterministically() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(
        &mut db,
        "c.xml",
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><pb n="1" FACS="b" Facs="a"/></body></text></TEI>"#,
    );
    load_map(
        &mut db,
        &EMANUS.replace("tei-pb[data-corresp]", "tei-pb").replace(
            r#"{ attribute = "corresp", regex = "^emanus:(\\d+)$" }"#,
            r#"{ attribute = "facs" }"#,
        ),
        &[],
    );
    assert_eq!(keys(&db), [("1".to_string(), "b".to_string())], "FACS sorts before Facs");
}

#[test]
fn test_reloading_a_file_keeps_an_image_another_file_binds() {
    let mut db = IrDb::open_in_memory().expect("open");
    let k = ingest(&mut db, "k.xml", KELLER);
    ingest(&mut db, "l.xml", &KELLER.replace("emanus:1", "emanus:2"));
    load_map(&mut db, EMANUS, &[]);
    // Both files bind 9 (header) and 900 (note); only `k.xml` binds 101.
    db.load_source_file(k, &KELLER.replace("emanus:101", "emanus:111"), &ConflictMap::default())
        .expect("reload");
    let keys: Vec<String> = db
        .conn()
        .prepare("SELECT key FROM image ORDER BY key")
        .expect("prepare")
        .query_map([], |r| r.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(keys, ["102", "103", "111", "201", "202", "203", "9", "900"]);
}

/// Every image's `(source, key, value)` and route key, in that order.
fn route_keys(db: &IrDb) -> Vec<(String, String, String, String)> {
    db.conn()
        .prepare("SELECT source, key, value, route_key FROM image ORDER BY source, key, value")
        .expect("prepare")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

/// The two editions and both sources in one map, the files ingested in
/// `order`.
fn two_editions(order: [(&str, &str); 2]) -> IrDb {
    let mut db = IrDb::open_in_memory().expect("open");
    for (name, xml) in order {
        ingest(&mut db, name, xml);
    }
    load_map(
        &mut db,
        &format!(
            "{EMANUS}\n{}",
            PARZIVAL_MAP.replace("[[rule]]\nname = \"pages\"", "[[rule]]\nname = \"g-pages\"")
        ),
        &[("pages.csv", PARZIVAL_TABLE)],
    );
    db
}

#[test]
fn test_route_key_is_16_hex_digits_of_the_images_address() {
    let db = two_editions([("g.xml", PARZIVAL), ("k.xml", KELLER)]);
    let keys = route_keys(&db);
    assert_eq!(keys.len(), 8, "{keys:?}");
    for (source, key, value, route_key) in &keys {
        assert_eq!(route_key, &image_resolve::route_key("images", source, key, value, 0));
        assert!(
            route_key.len() == 16 && route_key.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "{route_key}"
        );
    }
    // A key with two table rows has two images, and two route keys.
    let g001r: Vec<_> = keys.iter().filter(|(_, key, ..)| key == "g001r").collect();
    assert_eq!(g001r.len(), 2);
    assert_ne!(g001r[0].3, g001r[1].3);
}

#[test]
fn test_a_rebuild_keeps_every_route_key() {
    let mut db = two_editions([("g.xml", PARZIVAL), ("k.xml", KELLER)]);
    let first = route_keys(&db);
    // Ingested the other way round, the images take other ids.
    let other = two_editions([("k.xml", KELLER), ("g.xml", PARZIVAL)]);
    assert_eq!(route_keys(&other), first);
    db.with_lifecycle_tx(|tx| image_resolve::resolve_all(tx.conn()))
        .expect("resolve");
    assert_eq!(route_keys(&db), first);
}

#[test]
fn test_a_route_key_another_image_holds_goes_to_the_next_attempt() {
    let mut db = IrDb::open_in_memory().expect("open");
    ingest(&mut db, "k.xml", KELLER);
    let taken = image_resolve::route_key("images", "emanus", "101", "", 0);
    db.conn()
        .execute_batch(&format!(
            "INSERT INTO image_map (id, name, original_path, content_hash) VALUES (99, 'other', 'o.toml', 'h'); \
             INSERT INTO image (id, map_id, source, key, value, service_url, full_url, route_key) \
                 VALUES (999, 99, 's', 'k', '', 'https://iiif.invalid/k', 'https://iiif.invalid/k/full/max/0/default.jpg', '{taken}');"
        ))
        .expect("an image holding the key");
    load_map(&mut db, EMANUS, &[]);
    let keys = route_keys(&db);
    let page = keys
        .iter()
        .find(|(source, key, ..)| source == "emanus" && key == "101")
        .expect("the image");
    assert_eq!(page.3, image_resolve::route_key("images", "emanus", "101", "", 1));
    assert_ne!(page.3, taken);
}

/// Route keys are addresses in shared reading routes: the digest is fixed.
#[test]
fn test_route_key_digest_is_pinned() {
    assert_eq!(image_resolve::route_key("images", "emanus", "101", "", 0), "e13f8ff6d488d317");
    assert_eq!(image_resolve::route_key("images", "emanus", "101", "", 1), "3bad2a681fd8ad43");
    // Length prefixes keep the parts apart.
    assert_eq!(image_resolve::route_key("ab", "c", "", "", 0), "469ac483b5c81af8");
    assert_eq!(image_resolve::route_key("a", "bc", "", "", 0), "f32f9d6e454bdf86");
}
