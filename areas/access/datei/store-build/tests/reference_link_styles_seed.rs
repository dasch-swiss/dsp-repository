//! A view is seeded with the reference-link rules as ordinary Layer-2 rows,
//! on view creation and on a reseed; the served stylesheet carries them, an
//! operator's edit reaches it, and a second seed keeps the edit.

use datei_core_testing::ProjectBuilder;
use datei_store_build::files::{FileRole, LogicalPath, ProjectFiles};
use datei_store_build::ir::edited_css_seed::{seed_reference_link_rows, REFERENCE_LINK_GROUP};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_edited_styles, IrDb, IrError, ViewId};
use rusqlite::Connection;
use tempfile::TempDir;

const TEI: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>x <ptr target="#x"/></p></body></text>
</TEI>"##;

const ODD: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<schemaSpec ident="demo"/>
</body></text></TEI>"#;

const SEEDED: [(&str, &str); 4] = [
    (
        ":where(.datei-link-content:empty, .datei-link-trigger:empty)::before",
        r#"content: "→";"#,
    ),
    (
        ":where(.datei-link-trigger)",
        "font: inherit; text-align: inherit; background: none; border: 0; padding: 0; \
         color: LinkText; text-decoration: underline; cursor: pointer;",
    ),
    (
        ":where(.datei-link-popover)",
        "margin: 0; position-area: block-end span-inline-end; \
         position-try-fallbacks: flip-block, flip-inline, flip-block flip-inline;",
    ),
    (":where(.datei-link-popover > a)", "display: block;"),
];

fn files() -> ProjectFiles {
    let mut files = ProjectBuilder::new();
    files
        .insert(LogicalPath::new("model.odd").unwrap(), FileRole::Odd, ODD.as_bytes().to_vec())
        .unwrap();
    ProjectFiles::open(files.into_source()).unwrap()
}

/// A view `v` over one TEI file and the ODD, seeded as a new view.
fn seeded_view(dir: &TempDir) -> (IrDb, ViewId) {
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).unwrap();
    let tei = db
        .register_source_file(&LogicalPath::new("doc.xml").unwrap(), "doc.xml", ViewFileKind::Tei)
        .unwrap();
    let odd = db
        .register_source_file(&LogicalPath::new("model.odd").unwrap(), "model.odd", ViewFileKind::Odd)
        .unwrap();
    db.load_source_file(tei, TEI, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, tei, ViewFileKind::Tei, 0).unwrap();
    db.bind_view_file(view, odd, ViewFileKind::Odd, 0).unwrap();
    db.rebuild_route_map(view).unwrap();
    db.with_lifecycle_tx(|tx| {
        datei_store_build::pipeline::seed_edited_css_for_new_view(tx.conn(), &files(), "v", view)
    })
    .unwrap();
    (db, view)
}

/// The group's rows as `(selector, body)`, in order.
fn group(conn: &Connection, view: ViewId) -> Result<Vec<(String, String)>, IrError> {
    Ok(view_edited_styles::list_for_element(conn, view, REFERENCE_LINK_GROUP)?
        .into_iter()
        .map(|s| (s.selector, s.css_body))
        .collect())
}

fn seeded() -> Vec<(String, String)> {
    SEEDED.iter().map(|(s, b)| (s.to_string(), b.to_string())).collect()
}

fn served_css(conn: &Connection) -> Result<String, IrError> {
    let bytes: Vec<u8> = conn.query_row(
        "SELECT bytes FROM output_assets WHERE name = 'views/v/css/processed'",
        [],
        |r| r.get(0),
    )?;
    Ok(String::from_utf8(bytes).unwrap())
}

#[test]
fn a_new_view_is_seeded_with_the_link_rules_and_serves_them() {
    let dir = TempDir::new().unwrap();
    let (mut db, view) = seeded_view(&dir);
    let (rows, css) = db
        .with_lifecycle_tx(|tx| Ok((group(tx.conn(), view)?, served_css(tx.conn())?)))
        .unwrap();
    assert_eq!(rows, seeded());
    for (selector, body) in SEEDED {
        assert!(css.contains(&format!("{selector} {{ {body} }}")), "{selector} served: {css}");
    }
}

#[test]
fn an_edited_link_rule_is_served_and_a_second_seed_keeps_it() {
    let dir = TempDir::new().unwrap();
    let (mut db, view) = seeded_view(&dir);
    let (rows, css) = db
        .with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let arrow = &view_edited_styles::list_for_element(conn, view, REFERENCE_LINK_GROUP)?[0];
            view_edited_styles::update_body(conn, arrow.id, r#"content: "☞";"#)?;
            datei_store_build::pipeline::recompose_view_css(conn, "v", view)?;
            seed_reference_link_rows(conn, view)?;
            Ok((group(conn, view)?, served_css(conn)?))
        })
        .unwrap();
    let mut expected = seeded();
    expected[0].1 = r#"content: "☞";"#.to_string();
    assert_eq!(rows, expected);
    assert!(css.contains(&format!(r#"{} {{ content: "☞"; }}"#, SEEDED[0].0)), "{css}");
}

#[test]
fn a_reseed_seeds_the_link_rules_again() {
    let dir = TempDir::new().unwrap();
    let (mut db, view) = seeded_view(&dir);
    let (rows, css) = db
        .with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let arrow = &view_edited_styles::list_for_element(conn, view, REFERENCE_LINK_GROUP)?[0];
            view_edited_styles::update_body(conn, arrow.id, r#"content: "☞";"#)?;
            datei_store_build::pipeline::reseed_edited_css_from_extracted(conn, &files(), "v", view)?;
            Ok((group(conn, view)?, served_css(conn)?))
        })
        .unwrap();
    assert_eq!(rows, seeded());
    for (selector, body) in SEEDED {
        assert!(css.contains(&format!("{selector} {{ {body} }}")), "{selector} served: {css}");
    }
}
