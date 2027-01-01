//! What load stores for whitespace, by TEI P5's model (§1.3.1.1.6):
//! element-only content discards it (a gap between two children is a
//! boundary); mixed content reduces each run to one space, in the text or
//! as a gap between two tags, and deletes it at the element's edges.

use datei_store_build::ir::types::Gap;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{ContentModel, IrDb, Position, SpacingOverride, WhitespaceConfig};
use rusqlite::Connection;
use tempfile::NamedTempFile;

const TEI_NS: &str = "http://www.tei-c.org/ns/1.0";

/// One `nodes` row: element name (`None` for text), text, `ws_before`,
/// `ws_trailing`.
#[derive(Debug, PartialEq)]
struct Row {
    name: Option<String>,
    text: Option<String>,
    before: Gap,
    trailing: Gap,
}

/// Load `body` inside a `<TEI>` root and return the rows below the root,
/// in document order.
fn load(body: &str) -> Vec<Row> {
    load_with(&WhitespaceConfig::default(), body).0
}

/// [`load`] under `cfg`; also returns the whitespace configuration the
/// file's `source_files` row records.
fn load_with(cfg: &WhitespaceConfig, body: &str) -> (Vec<Row>, String) {
    let tmp = NamedTempFile::new().unwrap();
    let path = tmp.path().to_path_buf();
    let mut db = IrDb::open(&path).unwrap();
    db.set_whitespace_config(cfg).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("case.xml").unwrap(),
            "case.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(
        sf,
        &format!(r#"<TEI xmlns="{TEI_NS}">{body}</TEI>"#),
        &datei_store_build::odd::conflict::ConflictMap::default(),
    )
    .unwrap();
    db.close().unwrap();

    let conn = Connection::open(&path).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT element_name, text_value, ws_before, ws_trailing \
             FROM nodes WHERE parent_id IS NOT NULL ORDER BY doc_order",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok(Row {
                name: r.get(0)?,
                text: r.get(1)?,
                before: Gap::from_i64(r.get(2)?).expect("a stored gap"),
                trailing: Gap::from_i64(r.get(3)?).expect("a stored gap"),
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let loaded: String = conn
        .query_row("SELECT whitespace_config_json FROM source_files", [], |r| r.get(0))
        .unwrap();
    (rows, loaded)
}

fn trailing(mut row: Row, gap: Gap) -> Row {
    row.trailing = gap;
    row
}

fn el(name: &str, before: Gap) -> Row {
    Row {
        name: Some(name.to_string()),
        text: None,
        before,
        trailing: Gap::None,
    }
}

fn text(text: &str, before: Gap) -> Row {
    Row {
        name: None,
        text: Some(text.to_string()),
        before,
        trailing: Gap::None,
    }
}

#[test]
fn words_on_separate_lines_are_separated_by_a_space() {
    let rows = load("<p>\n  <w>a</w>\n  <w>b</w>\n</p>");
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            el("w", Gap::None),
            text("a", Gap::None),
            el("w", Gap::Space),
            text("b", Gap::None),
        ]
    );
}

#[test]
fn children_of_element_only_content_are_separated_by_a_boundary() {
    let rows = load("<choice>\n<am>m</am>\n<ex>de</ex>\n</choice>");
    assert_eq!(
        rows,
        vec![
            el("choice", Gap::None),
            el("am", Gap::None),
            text("m", Gap::None),
            el("ex", Gap::Boundary),
            text("de", Gap::None),
        ]
    );
}

#[test]
fn a_container_keeps_no_space_at_its_edges() {
    let rows = load("<p><w>Auftrag</w>\n<del>\n  <w>zu</w>\n  <w>einer</w>\n</del>\n<w>grossen</w></p>");
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            el("w", Gap::None),
            text("Auftrag", Gap::None),
            el("del", Gap::Space),
            el("w", Gap::None),
            text("zu", Gap::None),
            el("w", Gap::Space),
            text("einer", Gap::None),
            el("w", Gap::Space),
            text("grossen", Gap::None),
        ]
    );
}

#[test]
fn text_keeps_one_space_per_run_and_none_at_the_edges() {
    let rows = load("<p>  On \n   <date>8 August</date> wrote.\n  </p>");
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            text("On ", Gap::None),
            el("date", Gap::None),
            text("8 August", Gap::None),
            text(" wrote.", Gap::None),
        ]
    );
}

/// The enforcement of "Whitespace follows TEI" (`areas/access/datei/CONTEXT.md`):
/// pins the load-time gaps of correctly encoded TEI under the default
/// configuration. Comments and processing instructions, `xml:space="default"`,
/// `honour_xml_space = false` and overrides are covered by the tests around it.
/// An expected row here is part of that commitment: changing one changes the
/// commitment, which is DaTEI's owners' decision, not a test fix.
#[test]
fn whitespace_follows_tei() {
    struct Case {
        label: &'static str,
        body: &'static str,
        expected: Vec<Row>,
    }
    let cases = vec![
        Case {
            label: "mixed content, whitespace between two tags",
            body: "<p><w>a</w>\n<pc>:</pc></p>",
            expected: vec![
                el("p", Gap::None),
                el("w", Gap::None),
                text("a", Gap::None),
                el("pc", Gap::Space),
                text(":", Gap::None),
            ],
        },
        Case {
            label: "mixed content, no whitespace between two tags",
            body: "<p><w>a</w><pc>:</pc></p>",
            expected: vec![
                el("p", Gap::None),
                el("w", Gap::None),
                text("a", Gap::None),
                el("pc", Gap::None),
                text(":", Gap::None),
            ],
        },
        Case {
            label: "mixed content, each gap reads its own whitespace",
            body: "<p><w>a</w>\n<w>b</w><pc>.</pc></p>",
            expected: vec![
                el("p", Gap::None),
                el("w", Gap::None),
                text("a", Gap::None),
                el("w", Gap::Space),
                text("b", Gap::None),
                el("pc", Gap::None),
                text(".", Gap::None),
            ],
        },
        Case {
            label: "mixed content, whitespace at the start edge",
            body: "<p>\n  <w>a</w></p>",
            expected: vec![el("p", Gap::None), el("w", Gap::None), text("a", Gap::None)],
        },
        Case {
            label: "mixed content, whitespace at the end edge",
            body: "<p><w>a</w>\n</p>",
            expected: vec![el("p", Gap::None), el("w", Gap::None), text("a", Gap::None)],
        },
        Case {
            label: "whitespace next to text stays in the text",
            body: "<p>a \n <hi>b</hi></p>",
            expected: vec![
                el("p", Gap::None),
                text("a ", Gap::None),
                el("hi", Gap::None),
                text("b", Gap::None),
            ],
        },
        Case {
            label: "element-only content with whitespace",
            body: "<w>þ<choice>\n  <abbr>e</abbr>\n  <expan>en</expan>\n</choice>na</w>",
            expected: vec![
                el("w", Gap::None),
                text("þ", Gap::None),
                el("choice", Gap::None),
                el("abbr", Gap::None),
                text("e", Gap::None),
                el("expan", Gap::Boundary),
                text("en", Gap::None),
                text("na", Gap::None),
            ],
        },
        Case {
            label: "element-only content without whitespace",
            body: "<w><choice><orig>Av</orig><reg>Ave</reg></choice></w>",
            expected: vec![
                el("w", Gap::None),
                el("choice", Gap::None),
                el("orig", Gap::None),
                text("Av", Gap::None),
                el("reg", Gap::Boundary),
                text("Ave", Gap::None),
            ],
        },
        Case {
            label: "preserve scope, whitespace at the start edge",
            body: r#"<l xml:space="preserve"> <hi>x</hi></l>"#,
            expected: vec![el("l", Gap::None), el("hi", Gap::Space), text("x", Gap::None)],
        },
        Case {
            label: "preserve scope, no whitespace at the start edge",
            body: r#"<l xml:space="preserve"><hi>x</hi></l>"#,
            expected: vec![el("l", Gap::None), el("hi", Gap::None), text("x", Gap::None)],
        },
        Case {
            label: "preserve scope in element-only content",
            body: r#"<lg xml:space="preserve"><l>a</l> <l>b</l></lg>"#,
            expected: vec![
                el("lg", Gap::None),
                el("l", Gap::None),
                text("a", Gap::None),
                el("l", Gap::Space),
                text("b", Gap::None),
            ],
        },
        Case {
            label: "preserve scope, whitespace at the end edge",
            body: r#"<l xml:space="preserve"><hi>x</hi> </l>"#,
            expected: vec![
                trailing(el("l", Gap::None), Gap::Space),
                el("hi", Gap::None),
                text("x", Gap::None),
            ],
        },
        Case {
            label: "text with whitespace at element edges",
            body: "<p>\n a <hi>b</hi> c\n</p>",
            expected: vec![
                el("p", Gap::None),
                text("a ", Gap::None),
                el("hi", Gap::None),
                text("b", Gap::None),
                text(" c", Gap::None),
            ],
        },
    ];
    for Case { label, body, expected } in cases {
        assert_eq!(load(body), expected, "{label}: {body:?}");
    }
}

#[test]
fn text_inside_element_only_content_is_kept() {
    let rows = load("<listBibl>\n  stray   text\n  <bibl>x</bibl>\n</listBibl>");
    assert_eq!(
        rows,
        vec![
            el("listBibl", Gap::None),
            text("stray text", Gap::None),
            el("bibl", Gap::Boundary),
            text("x", Gap::None),
        ]
    );
}

#[test]
fn cdata_is_text_like_any_other() {
    let rows = load("<p>a<![CDATA[  b \n  c ]]>d</p>");
    assert_eq!(rows, vec![el("p", Gap::None), text("a b c d", Gap::None)]);
}

#[test]
fn a_no_break_space_is_content() {
    let rows = load("<p>a\u{00A0}\u{00A0}b</p>");
    assert_eq!(rows, vec![el("p", Gap::None), text("a\u{00A0}\u{00A0}b", Gap::None)]);
}

#[test]
fn a_comment_or_processing_instruction_does_not_split_a_run() {
    let rows = load("<p><w>a</w> <!-- c --> <?pi x?> <w>b</w> x <!-- c --> y</p>");
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            el("w", Gap::None),
            text("a", Gap::None),
            el("w", Gap::Space),
            text("b", Gap::None),
            text(" x y", Gap::None),
        ]
    );
}

#[test]
fn whitespace_around_an_empty_element_belongs_to_its_parent() {
    let rows = load("<l><w>a</w>\n<lb/>\n<w>b</w></l>");
    assert_eq!(
        rows,
        vec![
            el("l", Gap::None),
            el("w", Gap::None),
            text("a", Gap::None),
            el("lb", Gap::Space),
            el("w", Gap::Space),
            text("b", Gap::None),
        ]
    );
}

#[test]
fn an_element_outside_the_tei_namespace_has_mixed_content() {
    let rows = load(r#"<p><x:list xmlns:x="urn:x"><w>a</w> <w>b</w></x:list></p>"#);
    assert_eq!(rows[4], el("w", Gap::Space), "{rows:?}");
}

#[test]
fn whitespace_outside_the_root_element_is_not_content() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("case.xml").unwrap(),
            "case.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    let stats = db
        .load_source_file(
            sf,
            &format!("\n\n<TEI xmlns=\"{TEI_NS}\"><p>a</p></TEI>\n"),
            &datei_store_build::odd::conflict::ConflictMap::default(),
        )
        .unwrap();
    assert_eq!(stats.text_nodes, 1);
}

#[test]
fn a_preserve_scope_keeps_one_space_per_gap_with_whitespace() {
    let rows = load("<l xml:space=\"preserve\"><hi>Werth</hi> \n<lb/>dieser   Welt</l>");
    assert_eq!(
        rows,
        vec![
            el("l", Gap::None),
            el("hi", Gap::None),
            text("Werth", Gap::None),
            el("lb", Gap::Space),
            text("dieser Welt", Gap::None),
        ]
    );
}

#[test]
fn a_preserve_scope_keeps_the_spaces_at_its_elements_edges() {
    let rows = load(r#"<p xml:space="preserve"> <del> zu </del> </p>"#);
    assert_eq!(
        rows,
        vec![
            trailing(el("p", Gap::None), Gap::Space),
            el("del", Gap::Space),
            text(" zu ", Gap::None),
        ]
    );
}

#[test]
fn a_preserve_scope_spaces_children_of_element_only_content() {
    let rows = load(r#"<lg xml:space="preserve"><l>a</l> <l>b</l><l>c</l></lg>"#);
    assert_eq!(
        rows,
        vec![
            el("lg", Gap::None),
            el("l", Gap::None),
            text("a", Gap::None),
            el("l", Gap::Space),
            text("b", Gap::None),
            el("l", Gap::Boundary),
            text("c", Gap::None),
        ]
    );
}

#[test]
fn a_preserve_scope_covers_descendants_until_xml_space_default() {
    let rows = load(r#"<div xml:space="preserve"><p> a <hi> b </hi></p><p xml:space="default"> c </p></div>"#);
    assert_eq!(
        rows,
        vec![
            el("div", Gap::None),
            el("p", Gap::None),
            text(" a ", Gap::None),
            el("hi", Gap::None),
            text(" b ", Gap::None),
            el("p", Gap::Boundary),
            text("c", Gap::None),
        ]
    );
}

#[test]
fn an_unknown_xml_space_value_counts_as_default() {
    let rows = load(r#"<p xml:space="keep"> a </p>"#);
    assert_eq!(rows, vec![el("p", Gap::None), text("a", Gap::None)]);
}

#[test]
fn with_the_switch_off_xml_space_is_an_ordinary_attribute() {
    let cfg = WhitespaceConfig { honour_xml_space: false, ..WhitespaceConfig::default() };
    let (rows, _) = load_with(&cfg, r#"<p xml:space="preserve"> a  <hi>b</hi> </p>"#);
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            text("a ", Gap::None),
            el("hi", Gap::None),
            text("b", Gap::None),
        ]
    );
}

#[test]
fn a_content_model_override_replaces_the_tables() {
    let cfg = WhitespaceConfig {
        content_model: [
            ("p".to_string(), ContentModel::ElementOnly),
            ("choice".to_string(), ContentModel::Mixed),
        ]
        .into(),
        ..WhitespaceConfig::default()
    };
    let (rows, _) = load_with(&cfg, "<p><w>a</w>\n<w>b</w></p><choice><am>m</am>\n<ex>de</ex></choice>");
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            el("w", Gap::None),
            text("a", Gap::None),
            el("w", Gap::Boundary),
            text("b", Gap::None),
            el("choice", Gap::Boundary),
            el("am", Gap::None),
            text("m", Gap::None),
            el("ex", Gap::Space),
            text("de", Gap::None),
        ]
    );
}

#[test]
fn a_file_records_the_configuration_it_was_loaded_with() {
    let cfg = WhitespaceConfig { honour_xml_space: false, ..WhitespaceConfig::default() };
    let (_, loaded) = load_with(&cfg, "<p>a</p>");
    assert_eq!(loaded, serde_json::to_string(&cfg).unwrap());
}

/// An override deciding the gap `at` the elements `selector` matches.
fn decide(selector: &str, at: Position, space: bool, pattern: Option<&str>) -> SpacingOverride {
    SpacingOverride {
        selector: selector.into(),
        at: Some(at),
        space: Some(space),
        pattern: pattern.map(str::to_string),
        move_edges_out: false,
    }
}

fn move_edges_out(selector: &str) -> SpacingOverride {
    SpacingOverride {
        selector: selector.into(),
        at: None,
        space: None,
        pattern: None,
        move_edges_out: true,
    }
}

fn load_overridden(overrides: Vec<SpacingOverride>, body: &str) -> Vec<Row> {
    let cfg = WhitespaceConfig { overrides, ..WhitespaceConfig::default() };
    load_with(&cfg, body).0
}

#[test]
fn no_space_before_a_marker() {
    let rows = load_overridden(
        vec![decide("tei-ptr", Position::Before, false, None)],
        "<p><w>einer</w>\n<ptr/>\n<w>grossen</w></p>",
    );
    assert_eq!(rows[3], el("ptr", Gap::None));
    assert_eq!(rows[4], el("w", Gap::Space));
}

#[test]
fn no_space_before_a_word_that_is_a_punctuation_mark() {
    let rows = load_overridden(
        vec![decide("tei-w", Position::Before, false, Some("^[.,;:!]$"))],
        "<p><w>melden</w>\n<w>,</w>\n<w>dann</w>\n<w>...</w></p>",
    );
    let words: Vec<&Row> = rows.iter().filter(|r| r.name.as_deref() == Some("w")).collect();
    assert_eq!(
        words.iter().map(|r| r.before).collect::<Vec<_>>(),
        [Gap::None, Gap::None, Gap::Space, Gap::Space]
    );
}

#[test]
fn a_before_pattern_reads_the_text_of_the_elements_children() {
    let rows = load_overridden(
        vec![decide("tei-w", Position::Before, false, Some("^[.,;:!]$"))],
        "<p><w>x</w>\n<w><hi>,</hi></w></p>",
    );
    assert_eq!(rows[3], el("w", Gap::None));
}

#[test]
fn no_space_after_a_weak_hyphen() {
    let rows = load_overridden(
        vec![decide(r#"tei-pc[data-force="weak"]"#, Position::After, false, None)],
        "<p>Verh\u{e4}lt<pc force=\"weak\">-</pc>\n<lb/>niss</p>",
    );
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            text("Verh\u{e4}lt", Gap::None),
            el("pc", Gap::None),
            text("-", Gap::None),
            el("lb", Gap::None),
            text("niss", Gap::None),
        ]
    );
}

#[test]
fn edge_spaces_moved_out_land_in_the_text_beside_the_element() {
    let rows = load_overridden(vec![move_edges_out("tei-quote")], "<p>gegen<quote> die </quote>Narrethei</p>");
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            text("gegen ", Gap::None),
            el("quote", Gap::None),
            text("die", Gap::None),
            text(" Narrethei", Gap::None),
        ]
    );
}

#[test]
fn an_edge_space_moved_out_beside_an_element_is_its_gap() {
    let rows = load_overridden(
        vec![move_edges_out("tei-quote")],
        "<p><w>a</w><quote>\n<w>b</w>\n</quote><w>c</w></p>",
    );
    assert_eq!(rows[3], el("quote", Gap::Space));
    assert_eq!(rows[6], el("w", Gap::Space));
}

#[test]
fn a_space_after_an_element_where_the_following_text_matches() {
    let rows = load_overridden(
        vec![decide("tei-quote", Position::After, true, Some("^[^.,;:!?)]"))],
        "<p><quote>a</quote>nur <quote>b</quote>, so<quote>c</quote><hi>d</hi></p>",
    );
    assert_eq!(rows[3], text(" nur ", Gap::None));
    assert_eq!(rows[6], text(", so", Gap::None));
    assert_eq!(rows[9], el("hi", Gap::None), "no text follows: no match");
}

#[test]
fn a_space_before_an_element_at_its_parents_start_edge() {
    let rows = load_overridden(vec![decide("tei-w", Position::Before, true, None)], "<p><w>a</w></p>");
    assert_eq!(rows[1], el("w", Gap::Space));
}

#[test]
fn the_more_specific_override_wins_and_no_space_wins_a_tie() {
    let specific = load_overridden(
        vec![
            decide("tei-w", Position::After, true, None),
            decide(r#"tei-w[data-type="x"]"#, Position::Before, false, None),
        ],
        r#"<p><w>a</w><w type="x">b</w></p>"#,
    );
    assert_eq!(specific[3].before, Gap::None);
    let tie = load_overridden(
        vec![
            decide("tei-w", Position::Before, true, None),
            decide("tei-w", Position::After, false, None),
        ],
        "<p><w>a</w>\n<w>b</w></p>",
    );
    assert_eq!(tie[3].before, Gap::None);
}

#[test]
fn an_override_decides_a_gap_inside_a_preserve_scope() {
    let rows = load_overridden(
        vec![decide("tei-ptr", Position::Before, false, None)],
        r#"<p xml:space="preserve"><w>a</w> <ptr/></p>"#,
    );
    assert_eq!(rows[3], el("ptr", Gap::None));
}

#[test]
fn an_override_decides_a_gap_between_children_of_element_only_content() {
    let spaced = load_overridden(
        vec![decide("tei-ex", Position::Before, true, None)],
        "<choice><am>a</am><ex>b</ex></choice>",
    );
    assert_eq!(spaced[3], el("ex", Gap::Space));
    let joined = load_overridden(
        vec![decide("tei-l", Position::Around, false, None)],
        "<lg><l>a</l>\n<l>b</l></lg>",
    );
    assert_eq!(joined[3], el("l", Gap::None));
}

#[test]
fn a_page_or_column_break_inside_a_word_has_no_space_by_default() {
    for name in ["pb", "cb"] {
        for body in [
            format!("<p>Rat\n<{name} break=\"no\"/>\nhaus</p>"),
            format!("<p>Rat\n<{name} break=\"no\"/>haus</p>"),
            format!("<p>Rat<{name} break=\"no\"/>\nhaus</p>"),
        ] {
            assert_eq!(
                load(&body),
                vec![
                    el("p", Gap::None),
                    text("Rat", Gap::None),
                    el(name, Gap::None),
                    text("haus", Gap::None),
                ],
                "{body}"
            );
        }
        assert_eq!(
            load(&format!("<p><hi>Rat</hi>\n<{name} break=\"no\"/>\n<hi>haus</hi></p>")),
            vec![
                el("p", Gap::None),
                el("hi", Gap::None),
                text("Rat", Gap::None),
                el(name, Gap::None),
                el("hi", Gap::None),
                text("haus", Gap::None),
            ]
        );
    }
}

#[test]
fn a_break_that_parts_words_and_a_line_break_keep_their_spaces() {
    for milestone in ["<pb/>", "<pb break=\"yes\"/>", "<cb/>", "<lb break=\"no\"/>"] {
        let rows = load(&format!("<p>Rat\n{milestone}\nhaus</p>"));
        assert_eq!(rows[1], text("Rat ", Gap::None), "{milestone}");
        assert_eq!(rows[3], text(" haus", Gap::None), "{milestone}");
    }
}

#[test]
fn a_page_break_between_children_of_element_only_content_keeps_the_boundaries() {
    let rows = load("<lg>\n<l>a</l>\n<pb break=\"no\"/>\n<l>b</l>\n</lg>");
    assert_eq!(rows[3], el("pb", Gap::Boundary));
    assert_eq!(rows[4], el("l", Gap::Boundary));
}

#[test]
fn an_override_of_any_specificity_decides_over_the_default_for_a_break_inside_a_word() {
    let rows = load_overridden(
        vec![decide("tei-pb", Position::Around, true, None)],
        "<p>Rat<pb break=\"no\"/>haus</p>",
    );
    assert_eq!(rows[1], text("Rat ", Gap::None));
    assert_eq!(rows[3], text(" haus", Gap::None));
}

#[test]
fn no_space_around_a_line_break_inside_a_word() {
    let rows = load_overridden(
        vec![decide(r#"tei-pb[data-break="no"]"#, Position::Around, false, None)],
        "<p>curri\n<pb break=\"no\"/>\ncula</p>",
    );
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            text("curri", Gap::None),
            el("pb", Gap::None),
            text("cula", Gap::None),
        ]
    );
}

#[test]
fn literal_spaces_and_tool_line_breaks_need_no_override() {
    let rows = load("<l><name>Gahmvret</name> <name>ant</name> vn<choice>\n<am>m</am>\n<ex>de</ex>\n</choice> x</l>");
    assert_eq!(rows[3], el("name", Gap::Space));
    assert_eq!(rows[5], text(" vn", Gap::None));
    assert_eq!(rows[9], el("ex", Gap::Boundary));
    assert_eq!(rows[11], text(" x", Gap::None));
}

#[test]
fn an_invalid_override_is_refused_when_stored() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let cfg = WhitespaceConfig {
        overrides: vec![decide("ptr", Position::Before, false, None)],
        ..WhitespaceConfig::default()
    };
    assert!(db.set_whitespace_config(&cfg).is_err());
}

#[test]
fn an_empty_text_matches_no_pattern() {
    let rows = load_overridden(
        vec![decide("tei-quote", Position::After, true, Some("^[^.,]*$"))],
        "<p><quote>a</quote><hi>d</hi></p>",
    );
    assert_eq!(rows[3], el("hi", Gap::None));
}

#[test]
fn an_element_holding_whitespace_only_moves_one_space_out() {
    let rows = load_overridden(vec![move_edges_out("tei-quote")], "<p>a<quote> </quote>b</p>");
    assert_eq!(
        rows,
        vec![
            el("p", Gap::None),
            text("a ", Gap::None),
            el("quote", Gap::None),
            text("b", Gap::None),
        ]
    );
}
