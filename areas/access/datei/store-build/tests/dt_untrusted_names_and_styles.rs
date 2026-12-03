//! Operator-authored names and styles cannot escape the context they
//! are composed into.
//!
//! Slot, table, row and band names are their own CSS class tokens: they
//! land in a `class` attribute in rendered HTML and in a generated
//! selector in the composed stylesheet; `style_json` projects into
//! declarations inside a generated rule. Both reach public readers of a
//! published edition through the shared viewer/composer seam, and both
//! arrive over an unauthenticated API — and a config restore writes them
//! without passing through a handler at all. So the guarantees live in
//! the storage seam, and these tests pin them:
//!
//! - a name that breaks the name rule is refused by every write;
//! - a declaration that could close its rule composes to nothing;
//! - the same shapes are refused at save time with an addressable finding, so a rejected style
//!   never reaches storage.

use datei_store_build::ir::driven_grid::{self, DrivenBandDef, DrivenGridDef};
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::page_setup::{self, SlotFlags};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, SlotKind};
use datei_store_build::processing::css_writer::{
    compose_dt_css, css_property_is_ident, css_value_is_safe, style_json_findings,
};
use datei_store_build::processing::definition_validate::dt_validate_tables;
use tempfile::NamedTempFile;

/// Names that would break out of an HTML `class` attribute or a CSS
/// selector if they were stored.
const HOSTILE_NAMES: &[&str] = &[
    r#"a"><img src=x onerror=alert(1)>"#,
    "a}body{display:none",
    "a</style><script>alert(1)</script>",
    "a{color:red}",
    "a\"onmouseover=\"alert(1)",
    "a<>&'\"",
];

fn table_def(name: &str, row_name: &str) -> DtTableDef {
    DtTableDef {
        name: name.into(),
        containment_path: None,
        file_ids_json: None,
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: Some(r#"{"display":"block"}"#.into()),
        rows: vec![DtRowDef {
            name: row_name.into(),
            picker_element: "l".into(),
            filter_json: None,
            condition: "true".into(),
            style_json: Some(r#"{"display":"block"}"#.into()),
            level: None,
            cells: vec![DtCellDef {
                condition: "true".into(),
                value_json: None,
                style_json: Some(r#"{"display":"block"}"#.into()),
            }],
        }],
    }
}

fn refused<T>(r: Result<T, IrError>) -> bool {
    matches!(r, Err(IrError::InvalidConfig(_)))
}

#[test]
fn a_hostile_name_is_refused_by_every_write() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v").unwrap();

    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let conn = tx.conn();
        page_setup::seed_default(conn, view)?;
        let slot = page_setup::create_slot(conn, view, "lead", SlotKind::Text, SlotFlags::default(), "head", None)?;
        let table = dt_tables::create_table(conn, view, "persons")?;
        for name in HOSTILE_NAMES {
            assert!(
                refused(page_setup::create_slot(
                    conn,
                    view,
                    name,
                    SlotKind::Text,
                    SlotFlags::default(),
                    "head",
                    None,
                )),
                "slot create must refuse {name:?}"
            );
            assert!(
                refused(page_setup::update_slot(conn, slot, name, SlotFlags::default(), "head", None,)),
                "slot rename must refuse {name:?}"
            );
            assert!(
                refused(dt_tables::create_table(conn, view, name)),
                "table create must refuse {name:?}"
            );
            assert!(
                refused(dt_tables::save_definition(conn, table, &table_def(name, "verses"))),
                "table rename must refuse {name:?}"
            );
            assert!(
                refused(dt_tables::save_definition(conn, table, &table_def("persons", name))),
                "row name must refuse {name:?}"
            );
            let bands = DrivenGridDef {
                bands: vec![DrivenBandDef {
                    name: (*name).into(),
                    guard: "true".into(),
                    default_cell: None,
                    cells: vec![],
                }],
            };
            assert!(
                refused(driven_grid::save_definition(conn, view, &bands)),
                "band name must refuse {name:?}"
            );
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_reserved_table_name_is_refused_by_name() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v").unwrap();

    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let conn = tx.conn();
        page_setup::seed_default(conn, view)?;
        let table = dt_tables::create_table(conn, view, "persons")?;
        for name in ["row", "cell", "empty", "branch", "row-x", "cell-1-2"] {
            for result in [
                dt_tables::create_table(conn, view, name).map(|_| ()),
                dt_tables::save_definition(conn, table, &table_def(name, "verses")),
            ] {
                match result {
                    Err(IrError::InvalidConfig(message)) => {
                        assert!(message.contains(&format!("`{name}`")), "{message}");
                        assert!(message.contains("reserved"), "{message}");
                    }
                    other => panic!("table `{name}` must be refused, got {other:?}"),
                }
            }
            let findings = dt_validate_tables(&[table_def(name, "verses")]);
            assert!(
                findings
                    .iter()
                    .any(|f| f.field == "name" && f.message.contains(&format!("`{name}`"))),
                "{name}: {findings:?}"
            );
        }
        // A row may take those names: only a table's own class is shared.
        dt_tables::save_definition(conn, table, &table_def("persons", "row"))
    })
    .unwrap();
}

#[test]
fn a_valid_name_composes_into_its_own_selector() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v").unwrap();

    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        page_setup::seed_default(tx.conn(), view)?;
        let id = dt_tables::create_table(tx.conn(), view, "persons")?;
        dt_tables::save_definition(tx.conn(), id, &table_def("persons", "verse-2"))
    })
    .unwrap();

    let css = db
        .with_lifecycle_tx(|tx| compose_dt_css(tx.conn(), view))
        .unwrap()
        .expect("styled parts compose a block");
    assert!(css.contains(".datei-table-persons"), "{css}");
    assert!(css.contains(".datei-table-row-verse-2"), "{css}");
}

#[test]
fn declarations_that_could_leave_their_rule_are_refused() {
    // The predicate, directly.
    assert!(css_property_is_ident("margin"));
    assert!(css_property_is_ident("-webkit-box-shadow"));
    assert!(css_property_is_ident("--custom-prop"));
    assert!(!css_property_is_ident("color:red} html{display"));
    assert!(!css_property_is_ident("2margin"));
    assert!(!css_property_is_ident(""));

    assert!(css_value_is_safe("1px solid #ccc"));
    assert!(!css_value_is_safe("red} html{display:none"));
    assert!(!css_value_is_safe("red; position: fixed"));
    assert!(!css_value_is_safe("url(x) @import 'y'"));
    assert!(!css_value_is_safe("red /* } */"));
    assert!(!css_value_is_safe("</style><script>"));
    assert!(!css_value_is_safe("url(/x.png)"));
    assert!(!css_value_is_safe("url( '//host/x.png' )"));
    assert!(css_value_is_safe("url(x.png)"));
    assert!(!style_json_findings(r#"{"background":"url(/x.png)"}"#).is_empty());
    assert!(!style_json_findings(r#"{"raw":"color: red; background: URL(/x.png)"}"#).is_empty());

    // And through the save-time validator: every hostile shape is a
    // finding, so it never reaches storage.
    for blob in [
        r#"{"raw":"color: red} html{display:none} a{color:red"}"#,
        r#"{"color:red} html{display":"none"}"#,
        r#"{"margin":"1em; position: fixed"}"#,
        r#"{"raw":"@import url(//evil/x.css); color: red"}"#,
        "{not json",
        r#"{"margin":42}"#,
    ] {
        assert!(!style_json_findings(blob).is_empty(), "must be refused at save: {blob}");
    }

    // A legitimate blob passes, map and `raw` alike.
    assert!(style_json_findings(
        r#"{"margin":"1em 0","border-bottom":"1px solid","raw":"font-style: italic; color: #333"}"#
    )
    .is_empty());
}

#[test]
fn an_unsafe_declaration_composes_no_rule() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v").unwrap();

    // Reaching the composer with an unsafe blob means it was written
    // outside the save path (a config restore) — the composer is the
    // second line of defence and must still not emit it.
    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        page_setup::seed_default(tx.conn(), view)?;
        let id = dt_tables::create_table(tx.conn(), view, "painted")?;
        dt_tables::save_definition(
            tx.conn(),
            id,
            &DtTableDef {
                name: "painted".into(),
                containment_path: None,
                file_ids_json: None,
                restrict_to_current_chunk: false,
                condition: "true".into(),
                style_json: Some(r#"{"raw":"color: red} html{display:none} a{color:red","margin":"1em"}"#.into()),
                rows: Vec::new(),
            },
        )
    })
    .unwrap();

    let css = db
        .with_lifecycle_tx(|tx| compose_dt_css(tx.conn(), view))
        .unwrap()
        .expect("the safe declaration still composes");

    assert!(css.contains("margin: 1em;"), "the safe declaration survives: {css}");
    assert!(
        !css.contains("html{display:none") && !css.contains("html {"),
        "the escaping declaration must be dropped: {css}"
    );
    assert_eq!(css.matches('{').count(), 1, "exactly one rule was composed: {css}");
}
