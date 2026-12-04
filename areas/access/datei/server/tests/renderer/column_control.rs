//! The reader's column control: what it renders for a file-driven view.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use datei_web::viewer::carried_query::CarriedQuery;
use datei_web::viewer::column_control::{render_column_control, COLUMN_CONTROL_CSS_SKELETON};
use datei_web::viewer::focus::Focus;
use tempfile::TempDir;

/// One window over `wA`, `wB`; `wA`'s declaration abbreviates to `a <b>`.
fn seed() -> (TempDir, IrDb, ViewId) {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        conn.execute(
            "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
             VALUES (?1, 'win1', 0, NULL)",
            rusqlite::params![view.0],
        )?;
        for (i, col) in ["wA", "wB"].iter().enumerate() {
            conn.execute(
                "INSERT INTO driven_column (view_id, window_id, col_id, sort_index) \
                 VALUES (?1, 'win1', ?2, ?3)",
                rusqlite::params![view.0, col, i as i64],
            )?;
        }
        conn.execute(
            "INSERT INTO driven_column_meta (view_id, col_id, decl_json) VALUES (?1, 'wA', ?2)",
            rusqlite::params![view.0, r#"<witness xml:id="wA"><abbr>a &lt;b&gt;</abbr></witness>"#],
        )?;
        datei_store_build::ir::driven_grid_read::rebuild_axis(conn, view)?;
        Ok::<(), IrError>(())
    })
    .expect("seed");
    (tmp, db, view)
}

fn set_label(db: &mut IrDb, view: ViewId, label: &str) {
    let label = label.to_string();
    db.with_lifecycle_tx(|tx| {
        view_config::set(tx, view, &ViewConfigKey::ViewColumnControlLabel, &label)?;
        Ok::<(), IrError>(())
    })
    .expect("label");
}

fn render(db: &mut IrDb, view: ViewId, carried: &CarriedQuery) -> Option<String> {
    render_focused(db, view, carried, &Focus::default())
}

fn render_focused(db: &mut IrDb, view: ViewId, carried: &CarriedQuery, focus: &Focus) -> Option<String> {
    let inputs = |_: Option<&str>| vec![("chunk".to_string(), "2".to_string())];
    db.with_lifecycle_tx(|tx| {
        render_column_control(
            &datei_web::ReadHandle::new(tx.conn()),
            view,
            "/p/chunk/2",
            carried,
            &inputs,
            focus,
        )
    })
    .expect("render")
    .map(|m| m.into_string())
}

#[test]
fn unset_or_blank_label_renders_nothing() {
    let (_t, mut db, view) = seed();
    assert_eq!(render(&mut db, view, &CarriedQuery::default()), None);
    set_label(&mut db, view, "   ");
    assert_eq!(render(&mut db, view, &CarriedQuery::default()), None);
}

#[test]
fn label_and_headings_are_escaped() {
    let (_t, mut db, view) = seed();
    set_label(&mut db, view, "<b>Wit</b>");
    let html = render(&mut db, view, &CarriedQuery::default()).expect("control");
    assert!(html.contains("&lt;b&gt;Wit&lt;/b&gt;"), "{html}");
    assert!(html.contains("a &lt;b&gt;"), "{html}");
    assert!(!html.contains("<b>"), "{html}");
}

#[test]
fn one_form_per_witness_in_axis_order_each_toggling_its_own_witness() {
    let (_t, mut db, view) = seed();
    set_label(&mut db, view, "Witnesses");
    let html = render(&mut db, view, &CarriedQuery::of("wB", "")).expect("control");
    let a = html
        .find(r#"name="hide" value="wA,wB""#)
        .unwrap_or_else(|| panic!("wA shown, hiding it keeps wB hidden: {html}"));
    let b = html
        .find(r#"name="hide" value="""#)
        .unwrap_or_else(|| panic!("wB hidden, its button shows it: {html}"));
    assert!(html.contains(r#"name="chunk" value="2""#), "{html}");
    assert!(a < b);
}

#[test]
fn the_list_is_closed_until_the_focus_names_one_of_its_buttons() {
    let (_t, mut db, view) = seed();
    set_label(&mut db, view, "Witnesses");
    let closed = render(&mut db, view, &CarriedQuery::default()).expect("control");
    assert!(!closed.contains(" open"), "{closed}");
    assert!(!closed.contains("autofocus"), "{closed}");
    let focus = Focus::from_raw_query("focus=datei-driven-columns-opt-wB");
    let open = render_focused(&mut db, view, &CarriedQuery::default(), &focus).expect("control");
    assert!(open.contains(" open"), "{open}");
    assert_eq!(open.matches("autofocus").count(), 1, "{open}");
    assert!(open.contains(r#"aria-pressed="true" autofocus"#), "{open}");
}

#[test]
fn every_witness_may_be_hidden() {
    let (_t, mut db, view) = seed();
    set_label(&mut db, view, "Witnesses");
    let html = render(&mut db, view, &CarriedQuery::of("wA,wB", "")).expect("control");
    assert_eq!(html.matches(r#"aria-pressed="false""#).count(), 2, "{html}");
    assert!(html.contains(r#"name="hide" value="wB""#), "{html}");
    assert!(html.contains(r#"name="hide" value="wA""#), "{html}");
}

#[test]
fn option_ids_are_unique() {
    let (_t, mut db, view) = seed();
    set_label(&mut db, view, "Witnesses");
    let html = render(&mut db, view, &CarriedQuery::default()).expect("control");
    let ids: Vec<&str> = html.split(" id=\"").skip(1).map(|r| &r[..r.find('"').unwrap()]).collect();
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "{ids:?}");
}

#[test]
fn css_skeleton_lists_exactly_the_markup_classes() {
    let (_t, mut db, view) = seed();
    set_label(&mut db, view, "Witnesses");
    let html = render(&mut db, view, &CarriedQuery::default()).expect("control");
    let rules: Vec<&str> = COLUMN_CONTROL_CSS_SKELETON.lines().collect();
    assert_eq!(
        rules,
        [
            ".datei-driven-columns {}",
            ".datei-driven-columns-button {}",
            ".datei-driven-columns-option {}",
            ".datei-driven-columns-list {}"
        ]
    );
    for rule in rules {
        let class = rule.trim_start_matches('.').trim_end_matches(" {}");
        assert!(html.contains(&format!("class=\"{class}\"")), "{class}");
    }
}
