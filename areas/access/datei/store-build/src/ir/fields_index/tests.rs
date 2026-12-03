//! The extraction of field values over scrambled fixtures: units whose
//! display order is not their document order.

use std::collections::BTreeMap;

use tempfile::TempDir;

use super::extract::{cap_problems, extract_view, Problem, Row, MAX_PROBLEMS, OVERLAPPING_SQL};
use crate::ir::db::IrDbWrites;
use crate::ir::fields::{parse_fields_syntax, FieldDef};
use crate::ir::load::IrDbLoad;
use crate::ir::view_files::ViewFileKind;
use crate::ir::{IrDb, SourceFileId, ViewId};

const NS: &str = r#"xmlns="http://www.tei-c.org/ns/1.0""#;

struct Fx {
    _tmp: TempDir,
    db: IrDb,
    view: ViewId,
    files: Vec<SourceFileId>,
}

/// A node as `(id, doc_order, subtree_end)`.
type Node = (i64, i64, i64);

impl Fx {
    /// A view `v` bound to `docs` in order; no units yet.
    fn new(docs: &[String]) -> Fx {
        let tmp = TempDir::new().unwrap();
        let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
        let view = db.ensure_view("v").unwrap();
        let mut files = Vec::new();
        for (i, xml) in docs.iter().enumerate() {
            let path = format!("f{i}.xml");
            let sf = db
                .register_source_file(&crate::files::LogicalPath::new(&path).unwrap(), &path, ViewFileKind::Tei)
                .unwrap();
            db.load_source_file(sf, xml, &crate::odd::conflict::ConflictMap::default())
                .unwrap();
            db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).unwrap();
            files.push(sf);
        }
        Fx { _tmp: tmp, db, view, files }
    }

    fn view_name(&self) -> String {
        self.db
            .conn()
            .query_row("SELECT name FROM views WHERE id = ?1", [self.view.0], |r| r.get(0))
            .unwrap()
    }

    fn sql(&self, sql: &str) {
        self.db.conn().execute_batch(sql).unwrap();
    }

    /// The `nth` element `name` of file `file`.
    fn node(&self, file: usize, name: &str, nth: usize) -> Node {
        self.db
            .conn()
            .query_row(
                "SELECT id, doc_order, subtree_end FROM nodes \
                 WHERE source_file_id = ?1 AND element_name = ?2 \
                 ORDER BY doc_order LIMIT 1 OFFSET ?3",
                rusqlite::params![self.files[file].0, name, nth as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
    }

    /// The `doc_order` of the text run of `file` holding `needle`.
    fn text(&self, file: usize, needle: &str) -> i64 {
        self.db
            .conn()
            .query_row(
                "SELECT doc_order FROM nodes WHERE source_file_id = ?1 \
                 AND text_value LIKE '%' || ?2 || '%'",
                rusqlite::params![self.files[file].0, needle],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// The route map: `units` as `(root, last doc_order)` in document
    /// order, shown in the order `display` gives each (a permutation of
    /// `0..units.len()`).
    fn set_units(&self, units: &[(i64, i64)], display: &[i64]) {
        for (i, (root, end)) in units.iter().enumerate() {
            self.sql(&format!(
                "INSERT INTO route_map (view_id, chunk_idx, root_node_id, doc_order_end) \
                 VALUES ({v}, {i}, {root}, {end}); \
                 INSERT INTO chunk_orders (view_id, root_node_id, order_index) \
                 VALUES ({v}, {root}, {o});",
                v = self.view.0,
                o = display[i]
            ));
        }
    }

    /// One unit per node, in the order given, shown scrambled.
    fn set_node_units(&self, nodes: &[Node]) -> Vec<i64> {
        let display = scramble(nodes.len());
        let units: Vec<(i64, i64)> = nodes.iter().map(|n| (n.0, n.2)).collect();
        self.set_units(&units, &display);
        display
    }

    fn extract(&self, fields_json: &str) -> (Vec<Row>, Vec<Problem>) {
        let fields: Vec<FieldDef> = parse_fields_syntax("v", fields_json).unwrap();
        extract_view(self.db.conn(), self.view, &fields).unwrap()
    }
}

/// A permutation of `0..n` that is not the identity (for `n` > 1 coprime
/// with 5).
fn scramble(n: usize) -> Vec<i64> {
    assert!(!n.is_multiple_of(5));
    (0..n as i64).map(|i| (i * 5 + 2) % n as i64).collect()
}

fn field(element: &str, kind: &str, value: &str, extra: &str) -> String {
    format!(
        r#"[{{"id":"f","name":"F","type":"{kind}","element":"{element}","value":{value},
        "filterable":false,"sortable":false,"shown":true{extra}}}]"#
    )
}

fn text_field(element: &str, extra: &str) -> String {
    field(element, "text", r#""text""#, extra)
}

fn tei(body: &str) -> String {
    format!(r#"<TEI {NS}><teiHeader/><text><body>{body}</body></text></TEI>"#)
}

/// The values of each unit root: `(seq, value)`.
fn by_unit(rows: &[Row]) -> BTreeMap<i64, Vec<(i64, String)>> {
    let mut out: BTreeMap<i64, Vec<(i64, String)>> = BTreeMap::new();
    for r in rows {
        out.entry(r.root_node_id.0).or_default().push((r.seq, r.value.clone()));
    }
    for values in out.values_mut() {
        values.sort();
    }
    out
}

fn values(rows: &[Row], root: i64) -> Vec<String> {
    by_unit(rows)
        .remove(&root)
        .unwrap_or_default()
        .into_iter()
        .map(|(_, v)| v)
        .collect()
}

/// Twelve `<div n="k">`, each with the same `inner`.
fn twelve(inner: impl Fn(usize) -> String) -> Fx {
    let body: String = (0..12).map(|k| format!(r#"<div n="{k}">{}</div>"#, inner(k))).collect();
    let fx = Fx::new(&[tei(&body)]);
    let divs: Vec<Node> = (0..12).map(|k| fx.node(0, "div", k)).collect();
    fx.set_node_units(&divs);
    fx
}

#[test]
fn a_multi_valued_field_is_distinct_after_the_regex_in_document_order() {
    let fx = twelve(|k| {
        format!(
            r#"<name type="a">Bob, X{k}</name><name type="b">Al</name><name type="a">Bob, Y</name><name type="a">Cy, Z</name>"#
        )
    });
    let (rows, problems) = fx.extract(&text_field("name", r#","attr":{"name":"type","equals":"a"}"#));
    assert!(problems.is_empty());
    for k in 0..12 {
        let root = fx.node(0, "div", k).0;
        assert_eq!(
            values(&rows, root),
            [format!("Bob, X{k}"), "Bob, Y".into(), "Cy, Z".into()],
            "unit {k}"
        );
    }
    let (rows, _) = fx.extract(&text_field(
        "name",
        r#","attr":{"name":"type","equals":"a"},"regex":"^(\\w+),""#,
    ));
    for k in 0..12 {
        let root = fx.node(0, "div", k).0;
        let by = by_unit(&rows).remove(&root).unwrap();
        assert_eq!(by, [(0, "Bob".to_string()), (1, "Cy".to_string())]);
    }
    // No capture group: the whole match; no match: no value.
    let (rows, _) = fx.extract(&text_field("name", r#","regex":"X\\d+""#));
    let root = fx.node(0, "div", 3).0;
    assert_eq!(values(&rows, root), ["X3"]);
    assert_eq!(rows.len(), 12);
    // A group 1 that does not take part gives an empty value: no value.
    let (rows, _) = fx.extract(&text_field("name", r#","regex":"(\\d+)?Al""#));
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn an_attribute_value_is_read_and_a_missing_attribute_gives_no_value() {
    let fx = twelve(|k| {
        if k % 2 == 0 {
            r#"<name ref="a"/><name ref=" a  b "/><name/>"#.into()
        } else {
            "<name/>".into()
        }
    });
    let (rows, _) = fx.extract(&field("name", "text", r#"{"attribute":"ref"}"#, ""));
    assert_eq!(rows.len(), 12);
    for k in (0..12).step_by(2) {
        assert_eq!(values(&rows, fx.node(0, "div", k).0), ["a", "a b"]);
    }
    assert!(values(&rows, fx.node(0, "div", 1).0).is_empty());
}

#[test]
fn dates_are_distinct_by_their_range_and_read_from_the_named_attribute() {
    let fx = twelve(|_| {
        r#"<date when="2023-05-17" notBefore="1600"/><date when="2023-05-17T10:00:00Z"/>
           <date when="1500"/><date notBefore="1700"/><date/>"#
            .into()
    });
    let day = |y, m, d| super::values::days_from_civil(y, m, d) as f64;
    let got = |rows: &[Row], k: usize| -> Vec<(String, Option<f64>, Option<f64>)> {
        let root = fx.node(0, "div", k).0;
        let mut mine: Vec<&Row> = rows.iter().filter(|r| r.root_node_id.0 == root).collect();
        mine.sort_by_key(|r| r.seq);
        mine.iter().map(|r| (r.value.clone(), r.num_lo, r.num_hi)).collect()
    };
    let (rows, problems) = fx.extract(&field("date", "date", r#"{"attribute":"when"}"#, ""));
    assert!(problems.is_empty());
    for k in 0..12 {
        assert_eq!(
            got(&rows, k),
            [
                ("2023-05-17".into(), Some(day(2023, 5, 17)), Some(day(2023, 5, 17))),
                ("1500".into(), Some(day(1500, 1, 1)), Some(day(1500, 12, 31))),
            ],
            "unit {k}"
        );
    }
    // A bound leaves the other side open.
    let (rows, _) = fx.extract(&field("date", "date", r#"{"attribute":"notBefore"}"#, ""));
    for k in 0..12 {
        assert_eq!(
            got(&rows, k),
            [
                ("1600".into(), Some(day(1600, 1, 1)), None),
                ("1700".into(), Some(day(1700, 1, 1)), None),
            ],
            "unit {k}"
        );
    }
}

#[test]
fn a_date_read_from_several_attributes_takes_the_first_start_and_end() {
    let fx = twelve(|_| {
        r#"<date when="1834-07" notBefore="1800"/><date notBefore="1850" notAfter="1859"/>
           <date notAfter="1860"/><date/>"#
            .into()
    });
    let day = |y, m, d| super::values::days_from_civil(y, m, d) as f64;
    let (rows, problems) = fx.extract(&field("date", "date", r#"{"attributes":["when","notBefore","notAfter"]}"#, ""));
    assert!(problems.is_empty());
    let root = fx.node(0, "div", 3).0;
    let mut mine: Vec<&Row> = rows.iter().filter(|r| r.root_node_id.0 == root).collect();
    mine.sort_by_key(|r| r.seq);
    let got: Vec<(String, Option<f64>, Option<f64>)> =
        mine.iter().map(|r| (r.value.clone(), r.num_lo, r.num_hi)).collect();
    assert_eq!(
        got,
        [
            // @when gives both ends; @notBefore adds nothing.
            ("1834-07".into(), Some(day(1834, 7, 1)), Some(day(1834, 7, 31))),
            ("1850 – 1859".into(), Some(day(1850, 1, 1)), Some(day(1859, 12, 31))),
            ("1860".into(), None, Some(day(1860, 12, 31))),
        ]
    );
}

#[test]
fn an_unparseable_date_is_reported() {
    let fx = twelve(|k| {
        if k == 4 {
            r#"<date when="2023-02-30" notBefore="2000"/><date when="2023-02-30"/>"#.into()
        } else {
            "<date/>".into()
        }
    });
    let (rows, problems) = fx.extract(&field("date", "date", r#"{"attribute":"when"}"#, ""));
    assert!(rows.is_empty());
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].value, "2023-02-30");
    assert_eq!(problems[0].field, "f");
    assert_eq!(problems[0].view, fx.view_name());
}

#[test]
fn numbers_are_distinct_by_value_and_unparseable_ones_are_reported() {
    let fx = twelve(|_| {
        r#"<n v="1e3"/><n v="1000"/><n v=".5"/><n v="+5"/><n v="1,5"/><n v="inf"/><n v="1e400"/><n v="1,5"/>"#.into()
    });
    let (rows, problems) = fx.extract(&field("n", "number", r#"{"attribute":"v"}"#, ""));
    let root = fx.node(0, "div", 0).0;
    let mine: Vec<(String, Option<f64>, Option<f64>)> = rows
        .iter()
        .filter(|r| r.root_node_id.0 == root)
        .map(|r| (r.value.clone(), r.num_lo, r.num_hi))
        .collect();
    assert_eq!(
        mine,
        [
            ("1e3".to_string(), Some(1000.0), Some(1000.0)),
            (".5".to_string(), Some(0.5), Some(0.5)),
            ("+5".to_string(), Some(5.0), Some(5.0)),
        ]
    );
    // Each bad value once per unit.
    assert_eq!(problems.len(), 12 * 3);
    let mut bad: Vec<&str> = problems.iter().map(|p| p.value.as_str()).collect();
    bad.sort();
    bad.dedup();
    assert_eq!(bad, ["1,5", "1e400", "inf"]);
}

#[test]
fn problems_name_the_unit_by_its_display_position_and_label() {
    let fx = twelve(|k| format!(r#"<n v="x{k}"/>"#));
    let display = scramble(12);
    let labelled = fx.node(0, "div", 7).0;
    fx.sql(&format!(
        "INSERT INTO chunk_labels (view_id, root_node_id, label) VALUES ({}, {labelled}, 'Brief 7')",
        fx.view.0
    ));
    let (rows, problems) = fx.extract(&field("n", "number", r#"{"attribute":"v"}"#, ""));
    assert!(rows.is_empty());
    assert_eq!(problems.len(), 12);
    for (k, shown) in display.iter().enumerate() {
        let position = *shown as usize + 1;
        let p = problems.iter().find(|p| p.value == format!("x{k}")).unwrap();
        assert_eq!(p.position, position, "unit {k}");
        let expected = if k == 7 {
            "Brief 7".to_string()
        } else {
            format!("Chunk {position}")
        };
        assert_eq!(p.label, expected);
    }
}

fn problem(view: &str, position: usize, field: &str, value: &str) -> Problem {
    Problem {
        view: view.into(),
        position,
        label: format!("L{position}"),
        field: field.into(),
        value: value.into(),
    }
}

#[test]
fn problems_are_sorted_by_view_unit_field_value_and_capped() {
    let mut all = Vec::new();
    for position in (1..=11).rev() {
        for value in ["b", "a", "c", "d", "e"] {
            all.push(problem("v2", position, "f", value));
        }
    }
    all.push(problem("v1", 9, "z", "z"));
    all.push(problem("v1", 9, "a", "z"));
    let total = all.len();
    let (kept, rest) = cap_problems(all);
    assert_eq!(kept.len(), MAX_PROBLEMS);
    assert_eq!(rest, total - MAX_PROBLEMS);
    assert_eq!((kept[0].view.as_str(), kept[0].field.as_str()), ("v1", "a"));
    assert_eq!(kept[1].field, "z");
    assert_eq!((kept[2].position, kept[2].value.as_str()), (1, "a"));
    assert_eq!(kept[4].value, "c");
    let (few, none) = cap_problems(vec![problem("v", 1, "f", "x")]);
    assert_eq!((few.len(), none), (1, 0));
}

#[test]
fn an_ancestor_inside_the_unit_must_strictly_enclose_the_element() {
    let fx = twelve(|k| {
        format!(
            r#"<correspAction type="sent"><persName>S{k}</persName></correspAction>
               <correspAction type="received"><persName>R{k}</persName></correspAction>
               <persName>Free{k}</persName>"#
        )
    });
    let (rows, _) = fx.extract(&text_field("persName", r#","ancestor":"correspAction""#));
    let (sent, _) = fx.extract(&text_field(
        "persName",
        r#","ancestor":"correspAction","ancestor_attr":{"name":"type","equals":"sent"}"#,
    ));
    let (has_type, _) = fx.extract(&text_field(
        "persName",
        r#","ancestor":"correspAction","ancestor_attr":{"name":"type"}"#,
    ));
    for k in 0..12 {
        let root = fx.node(0, "div", k).0;
        assert_eq!(values(&rows, root), [format!("S{k}"), format!("R{k}")]);
        assert_eq!(values(&sent, root), [format!("S{k}")]);
        assert_eq!(values(&has_type, root), [format!("S{k}"), format!("R{k}")]);
    }
}

#[test]
fn an_ancestor_outside_the_unit_counts() {
    let body: String = (0..12)
        .map(|k| {
            let kind = if k % 2 == 0 { "sent" } else { "received" };
            format!(r#"<correspAction type="{kind}"><ab><persName>P{k}</persName></ab></correspAction>"#)
        })
        .collect();
    let fx = Fx::new(&[tei(&body)]);
    let abs: Vec<Node> = (0..12).map(|k| fx.node(0, "ab", k)).collect();
    fx.set_node_units(&abs);
    let (rows, _) = fx.extract(&text_field(
        "persName",
        r#","ancestor":"correspAction","ancestor_attr":{"name":"type","equals":"sent"}"#,
    ));
    for (k, ab) in abs.iter().enumerate() {
        let expected: Vec<String> = if k % 2 == 0 { vec![format!("P{k}")] } else { vec![] };
        assert_eq!(values(&rows, ab.0), expected, "unit {k}");
    }
    let (rows, _) = fx.extract(&text_field("persName", r#","ancestor":"ab""#));
    assert_eq!(rows.len(), 12);
    let (rows, _) = fx.extract(&text_field("persName", r#","ancestor":"persName""#));
    assert!(rows.is_empty());
}

#[test]
fn an_element_is_not_its_own_ancestor() {
    let body: String =
        (0..11).map(|k| format!("<ab>x{k}</ab>")).collect::<String>() + r#"<div n="outer"><div n="inner"/></div>"#;
    let fx = Fx::new(&[tei(&body)]);
    let outer = fx.node(0, "div", 0);
    let mut units: Vec<Node> = (0..11).map(|k| fx.node(0, "ab", k)).collect();
    units.push(outer);
    fx.set_node_units(&units);
    let (rows, _) = fx.extract(&field("div", "text", r#"{"attribute":"n"}"#, r#","ancestor":"div""#));
    assert_eq!(values(&rows, outer.0), ["inner"]);
    assert_eq!(rows.len(), 1);
}

#[test]
fn an_xml_id_reads_and_matches_as_its_source_value() {
    let body: String = (0..12)
        .map(|k| match k {
            1 | 2 => r#"<name xml:id="a"/>"#.to_string(),
            3 => r#"<name xml:id="a__dup7"/>"#.to_string(),
            _ => format!(r#"<name xml:id="n{k}"/>"#),
        })
        .map(|n| format!("<div>{n}</div>"))
        .collect();
    let fx = Fx::new(&[tei(&body)]);
    let collided: i64 = fx
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM nodes WHERE xml_id_collision != 0", [], |r| r.get(0))
        .unwrap();
    assert_eq!(collided, 1, "the second `a` is a collision");
    let divs: Vec<Node> = (0..12).map(|k| fx.node(0, "div", k)).collect();
    fx.set_node_units(&divs);
    let xml_id = r#"{"attribute":"xml:id"}"#;
    let (rows, _) = fx.extract(&field("name", "text", xml_id, r#","attr":{"name":"xml:id","equals":"a"}"#));
    let by = by_unit(&rows);
    assert_eq!(by.len(), 2, "{by:?}");
    assert_eq!(values(&rows, divs[1].0), ["a"]);
    assert_eq!(values(&rows, divs[2].0), ["a"]);
    // The source id `a__dup7` is not the source value `a`.
    let (rows, _) = fx.extract(&field(
        "name",
        "text",
        xml_id,
        r#","attr":{"name":"xml:id","equals":"a__dup7"}"#,
    ));
    assert_eq!(values(&rows, divs[3].0), ["a__dup7"]);
    assert_eq!(rows.len(), 1);
    let (rows, _) = fx.extract(&field("name", "text", xml_id, r#","attr":{"name":"xml:id"}"#));
    assert_eq!(rows.len(), 12);
    assert_eq!(values(&rows, divs[2].0), ["a"]);
}

/// A file with a title in its header and one in its body.
fn titled(k: usize) -> String {
    format!(
        r#"<TEI {NS}><teiHeader><fileDesc><titleStmt><title>H{k}</title></titleStmt></fileDesc></teiHeader><text><body><div><title>B{k}</title></div></body></text></TEI>"#
    )
}

#[test]
fn the_teiheader_belongs_to_a_whole_tei_unit_only() {
    // Files 0..10: one whole TEI each. File 10: split in two, its first
    // unit rooted at the TEI. File 11: a teiCorpus.
    let mut docs: Vec<String> = (0..10).map(titled).collect();
    docs.push(titled(10));
    docs.push(format!(
        r#"<teiCorpus {NS}><teiHeader><fileDesc><titleStmt><title>CH</title></titleStmt></fileDesc></teiHeader>{}</teiCorpus>"#,
        titled(11).replace(&format!(" {NS}"), "")
    ));
    let fx = Fx::new(&docs);
    let mut units: Vec<(i64, i64)> = Vec::new();
    for k in 0..10 {
        let t = fx.node(k, "TEI", 0);
        units.push((t.0, t.2));
    }
    let t10 = fx.node(10, "TEI", 0);
    let div10 = fx.node(10, "div", 0);
    let cut = div10.1 - 1;
    units.push((t10.0, cut));
    units.push((div10.0, t10.2));
    let corpus = fx.node(11, "teiCorpus", 0);
    units.push((corpus.0, corpus.2));
    let inner = fx.node(11, "TEI", 0);
    units.push((inner.0, inner.2));
    let n = units.len();
    assert_eq!(n, 14);
    fx.set_units(&units, &scramble(n));

    let (rows, _) = fx.extract(&text_field("title", ""));
    for k in 0..10 {
        assert_eq!(values(&rows, fx.node(k, "TEI", 0).0), [format!("H{k}"), format!("B{k}")]);
    }
    assert!(values(&rows, t10.0).is_empty(), "no header, no body in it");
    assert_eq!(values(&rows, div10.0), ["B10"]);
    assert!(
        !values(&rows, corpus.0).contains(&"CH".to_string()),
        "a teiCorpus root gives no header"
    );
    assert_eq!(values(&rows, corpus.0), ["B11"]);
    assert_eq!(values(&rows, inner.0), ["H11", "B11"]);
}

#[test]
fn a_unit_rooted_inside_the_teiheader_holds_its_own_elements() {
    // One file whose header lists 12 persons, each person a unit.
    let persons: String = (0..12).map(|k| format!("<person><persName>P{k}</persName></person>")).collect();
    let doc = format!(
        r#"<TEI {NS}><teiHeader><fileDesc><titleStmt><title>T</title></titleStmt></fileDesc><profileDesc><particDesc><listPerson>{persons}</listPerson></particDesc></profileDesc></teiHeader><text><body><p><persName>Body</persName></p></body></text></TEI>"#
    );
    let fx = Fx::new(&[doc]);
    let units: Vec<Node> = (0..12).map(|k| fx.node(0, "person", k)).collect();
    fx.set_node_units(&units);
    let (rows, _) = fx.extract(&text_field("persName", ""));
    for (k, unit) in units.iter().enumerate() {
        assert_eq!(values(&rows, unit.0), [format!("P{k}")]);
    }
    assert_eq!(rows.len(), 12);
}

#[test]
fn an_element_across_a_split_cut_belongs_to_each_unit_with_a_leaf_of_it() {
    let body: String = (0..10).map(|k| format!("<ab>x{k}</ab>")).collect::<String>()
        + "<p>aaa <hi>bbb<pb/>ccc</hi> ddd<name>only-late</name></p>";
    let fx = Fx::new(&[tei(&body)]);
    let tei_root = fx.node(0, "TEI", 0);
    let pb = fx.node(0, "pb", 0);
    let early_end = fx.text(0, "bbb");
    let mut units: Vec<(i64, i64)> = vec![(tei_root.0, early_end), (pb.0, tei_root.2)];
    for k in 0..10 {
        let ab = fx.node(0, "ab", k);
        units.push((ab.0, ab.2));
    }
    let order = |root: i64| -> i64 {
        fx.db
            .conn()
            .query_row("SELECT doc_order FROM nodes WHERE id = ?1", [root], |r| r.get(0))
            .unwrap()
    };
    units.sort_by_key(|u| order(u.0));
    let n = units.len();
    fx.set_units(&units, &scramble(n));

    let (rows, _) = fx.extract(&text_field("hi", ""));
    assert_eq!(values(&rows, tei_root.0), ["bbbccc"]);
    assert_eq!(values(&rows, pb.0), ["bbbccc"]);
    assert_eq!(rows.len(), 2);
    let (rows, _) = fx.extract(&text_field("name", ""));
    assert!(values(&rows, tei_root.0).is_empty());
    assert_eq!(values(&rows, pb.0), ["only-late"]);
    let (rows, _) = fx.extract(&text_field("p", ""));
    assert_eq!(rows.len(), 2, "the paragraph straddles the cut too");
}

#[test]
fn an_element_open_at_a_cut_is_found_past_a_closed_subtree_before_it() {
    let body: String = (0..10).map(|k| format!("<ab>x{k}</ab>")).collect::<String>()
        + "<p>aaa <hi>bbb <name>deep</name></hi><pb/>ccc</p>";
    let fx = Fx::new(&[tei(&body)]);
    let tei_root = fx.node(0, "TEI", 0);
    let pb = fx.node(0, "pb", 0);
    let early_end = fx.text(0, "deep");
    let mut units: Vec<(i64, i64)> = vec![(tei_root.0, early_end), (pb.0, tei_root.2)];
    for k in 0..10 {
        let ab = fx.node(0, "ab", k);
        units.push((ab.0, ab.2));
    }
    let order = |root: i64| -> i64 {
        fx.db
            .conn()
            .query_row("SELECT doc_order FROM nodes WHERE id = ?1", [root], |r| r.get(0))
            .unwrap()
    };
    units.sort_by_key(|u| order(u.0));
    let n = units.len();
    fx.set_units(&units, &scramble(n));

    let (rows, _) = fx.extract(&text_field("p", ""));
    assert_eq!(values(&rows, pb.0), ["aaa bbb deepccc"]);
    let (rows, _) = fx.extract(&text_field("hi", ""));
    assert_eq!(values(&rows, tei_root.0), ["bbb deep"]);
    assert_eq!(rows.len(), 1);
}

#[test]
fn an_element_in_nested_containers_belongs_to_both() {
    let body: String = (0..10).map(|k| format!("<ab>x{k}</ab>")).collect::<String>()
        + r#"<div n="1"><div n="2"><name>X</name></div><name>Y</name></div>"#;
    let fx = Fx::new(&[tei(&body)]);
    let outer = fx.node(0, "div", 0);
    let inner = fx.node(0, "div", 1);
    let mut units: Vec<Node> = (0..10).map(|k| fx.node(0, "ab", k)).collect();
    units.push(outer);
    units.push(inner);
    fx.set_node_units(&units);
    let (rows, _) = fx.extract(&text_field("name", ""));
    assert_eq!(values(&rows, outer.0), ["X", "Y"]);
    assert_eq!(values(&rows, inner.0), ["X"]);
    assert_eq!(rows.len(), 3);
}

#[test]
fn a_text_field_reads_the_text_under_the_views_whitespace_rules() {
    let fx = twelve(|_| "<name><w>Zur</w><w>Warnung</w></name><name>  A \n  B </name>".into());
    let (rows, _) = fx.extract(&text_field("name", ""));
    let root = fx.node(0, "div", 5).0;
    assert_eq!(values(&rows, root), ["ZurWarnung", "A B"]);
    fx.sql(&format!(
        "INSERT INTO view_config (view_id, key, value) \
         VALUES ({}, 'whitespace.rules', '[{{\"after\":\"tei-w\"}}]')",
        fx.view.0
    ));
    let (rows, _) = fx.extract(&text_field("name", ""));
    assert_eq!(values(&rows, root), ["Zur Warnung", "A B"]);
}

#[test]
fn read_view_gives_units_in_display_order_with_their_values_and_the_missing_state() {
    let fx = twelve(|k| format!(r#"<n v="x{k}"/>"#));
    let display = scramble(12);
    let labelled = fx.node(0, "div", 7).0;
    fx.sql(&format!(
        "INSERT INTO chunk_labels (view_id, root_node_id, label) VALUES ({v}, {labelled}, 'Brief 7');
         INSERT INTO field_values (view_id, root_node_id, field_id, seq, value, num_lo, num_hi)
         VALUES ({v}, {labelled}, 'b', 0, '1849', 10.0, NULL),
                ({v}, {labelled}, 'a', 1, 'y', NULL, NULL),
                ({v}, {labelled}, 'a', 0, 'x', NULL, NULL);",
        v = fx.view.0
    ));
    let rows = super::read_view(fx.db.conn(), fx.view).unwrap();
    assert!(rows.fields_missing);
    assert_eq!(rows.units.len(), 12);
    for (i, unit) in rows.units.iter().enumerate() {
        assert_eq!(unit.n, i);
    }
    let at = display[7] as usize;
    let unit = &rows.units[at];
    assert_eq!(unit.label, "Brief 7");
    let held: Vec<_> = unit
        .values
        .iter()
        .map(|r| (r.field_id.as_str(), r.seq, r.value.as_str(), r.num_lo, r.num_hi))
        .collect();
    assert_eq!(
        held,
        [
            ("a", 0, "x", None, None),
            ("a", 1, "y", None, None),
            ("b", 0, "1849", Some(10.0), None)
        ]
    );
    let other = rows.units.iter().find(|u| u.n != at).unwrap();
    assert!(other.values.is_empty());
    assert_eq!(other.label, format!("Chunk {}", other.n + 1));
    fx.sql("INSERT INTO field_meta (id, fingerprint, built_at) VALUES (1, 'f', 't')");
    assert!(!super::read_view(fx.db.conn(), fx.view).unwrap().fields_missing);
}

#[test]
fn finder_fields_are_the_definitions_without_their_extraction_members() {
    let fx = twelve(|_| String::new());
    let json = r#"[
      {"id":"date","name":"Datum","type":"date","element":"date","value":{"attribute":"when"},
       "filterable":false,"sortable":true,"shown":true},
      {"id":"who","name":"Wer","type":"text","element":"persName","value":"text","collation":"de",
       "filterable":true,"sortable":false,"shown":false}]"#;
    fx.db
        .conn()
        .execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, 'finder.fields', ?2)",
            rusqlite::params![fx.view.0, json],
        )
        .unwrap();
    let fields = super::finder_fields(fx.db.conn(), fx.view).unwrap();
    assert_eq!(
        fields,
        [
            super::FinderField {
                id: "date".into(),
                name: "Datum".into(),
                kind: crate::ir::fields::FieldType::Date,
                collation: None,
                filterable: false,
                sortable: true,
                shown: true,
            },
            super::FinderField {
                id: "who".into(),
                name: "Wer".into(),
                kind: crate::ir::fields::FieldType::Text,
                collation: Some("de".into()),
                filterable: true,
                sortable: false,
                shown: false,
            },
        ]
    );
}

/// The plan of the overlap query over `units` (`[file, lo, hi, unit root]`)
/// for elements `name`, as `EXPLAIN QUERY PLAN` details.
fn overlap_plan(fx: &Fx, units: &str, name: &str) -> Vec<String> {
    let conn = fx.db.conn();
    conn.execute_batch("ANALYZE").unwrap();
    let mut stmt = conn
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {OVERLAPPING_SQL}\
             SELECT c.unit, n.id FROM c CROSS JOIN nodes n ON n.id = c.node"
        ))
        .unwrap();
    let steps = stmt
        .query_map(rusqlite::params![units, name], |r| r.get::<_, String>(3))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    steps
}

#[test]
fn the_overlap_query_reads_only_around_each_unit() {
    let docs: Vec<String> = (0..12).map(|k| tei(&format!("<p>x{k} <hi>y{k}</hi></p>"))).collect();
    let fx = Fx::new(&docs);
    let units: Vec<[i64; 4]> = (0..12)
        .map(|k| {
            let (id, lo, hi) = fx.node(k, "p", 0);
            [fx.files[k].0, lo, hi, id]
        })
        .collect();
    let steps = overlap_plan(&fx, &serde_json::to_string(&units).unwrap(), "hi");
    assert!(
        steps.iter().any(|s| s.contains("idx_nodes_source_element_doc_order")
            && s.contains("doc_order>")
            && s.contains("doc_order<")),
        "elements opening in a unit come from a doc_order range bounded on both sides: {steps:?}"
    );
    for step in &steps {
        assert!(
            !step.starts_with("SCAN n") && !step.contains("idx_nodes_element_name"),
            "no step reads nodes beyond a unit and its ancestors: {steps:?}"
        );
    }
}
