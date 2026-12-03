//! Resolving a TOC against the views as they stand.
//!
//! A link stores its target and nothing else, so its heading comes
//! from the target every render. These tests pin that: a renamed window
//! changes what the TOC shows with no edit to the declaration, and a
//! target that is not there resolves to a reason rather than to a
//! neighbour.

use datei_store_build::ir::toc_read::{resolve_toc, LinkTarget, ResolvedEntry, ResolvedKind, ResolvedLink, Unresolved};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{toc, IrDb, ViewId};
use tempfile::TempDir;

fn setup() -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path().join("proj");
    std::fs::create_dir_all(&root).expect("mkdir");
    let db = IrDb::open(&root.join(".tei-ir.sqlite")).expect("open");
    (dir, db)
}

/// A `file_driven` view with the named windows, in the given order.
fn driven_view(db: &mut IrDb, name: &str, windows: &[(&str, &str)]) -> ViewId {
    db.with_lifecycle_tx(|tx| {
        let view = tx.conn().query_row(
            "INSERT INTO views (name, label) VALUES (?1, ?1) RETURNING id",
            rusqlite::params![name],
            |r| r.get::<_, i64>(0),
        )?;
        let view = ViewId(view);
        view_config::set(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )?;
        for (idx, (window_id, label)) in windows.iter().enumerate() {
            tx.conn().execute(
                "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![view.0, window_id, idx as i64, label],
            )?;
        }
        Ok(view)
    })
    .expect("driven view")
}

const DECLARATION: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
  <list type="toc">
    <item><list><head>Génesis</head>
      <item corresp="bibles#GEN.1"/>
      <item corresp="bibles#GEN.2"/>
    </list></item>
  </list>
</standOff></TEI>"##;

fn load(db: &mut IrDb, xml: &str) -> i64 {
    db.with_lifecycle_tx(|tx| toc::load(tx.conn(), "books", toc::TocRole::Panel, "books.xml", xml))
        .expect("load")
        .toc_id
}

/// The leaves' links, in order.
fn leaves(entries: &[ResolvedEntry]) -> Vec<&ResolvedLink> {
    entries
        .iter()
        .filter_map(|e| match &e.kind {
            ResolvedKind::Leaf(link) => Some(link),
            _ => None,
        })
        .collect()
}

/// The leaf routing to `window`.
fn leaf<'a>(entries: &'a [ResolvedEntry], window: &str) -> &'a ResolvedLink {
    leaves(entries)
        .into_iter()
        .find(|l| l.target == LinkTarget::Window(window.to_string()))
        .expect("the leaf")
}

#[test]
fn a_leaf_takes_its_heading_from_the_window() {
    let (_tmp, mut db) = setup();
    driven_view(&mut db, "bibles", &[("GEN.1", "Génesis 1"), ("GEN.2", "Génesis 2")]);
    let toc_id = load(&mut db, DECLARATION);

    let entries = db.with_lifecycle_tx(|tx| resolve_toc(tx.conn(), toc_id)).expect("resolve");

    let labels: Vec<&str> = leaves(&entries).iter().map(|l| l.label.as_str()).collect();
    assert_eq!(labels, vec!["Génesis 1", "Génesis 2"]);
}

/// The whole reason a leaf stores no heading: renaming the window is
/// enough, and the declaration is never touched.
#[test]
fn a_renamed_window_changes_what_the_toc_shows() {
    let (_tmp, mut db) = setup();
    let view = driven_view(&mut db, "bibles", &[("GEN.1", "Génesis 1"), ("GEN.2", "Génesis 2")]);
    let toc_id = load(&mut db, DECLARATION);

    db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "UPDATE driven_window SET label = 'Bereshit 1' \
             WHERE view_id = ?1 AND window_id = 'GEN.1'",
            rusqlite::params![view.0],
        )?;
        Ok(())
    })
    .expect("rename");

    let entries = db.with_lifecycle_tx(|tx| resolve_toc(tx.conn(), toc_id)).expect("resolve");
    let first = leaf(&entries, "GEN.1");
    assert_eq!(first.label, "Bereshit 1");
    assert!(first.is_link(), "it still routes");
}

#[test]
fn a_branch_keeps_its_declared_heading() {
    let (_tmp, mut db) = setup();
    driven_view(&mut db, "bibles", &[("GEN.1", "Génesis 1"), ("GEN.2", "Génesis 2")]);
    let toc_id = load(&mut db, DECLARATION);

    let entries = db.with_lifecycle_tx(|tx| resolve_toc(tx.conn(), toc_id)).expect("resolve");
    let branch = entries
        .iter()
        .find_map(|e| match &e.kind {
            ResolvedKind::Branch { heading, .. } => Some(heading),
            _ => None,
        })
        .expect("the branch");
    assert_eq!(branch, "Génesis");
    assert_eq!(entries[0].links().count(), 0, "a branch routes nowhere");
}

#[test]
fn an_absent_window_resolves_unresolved_not_to_a_neighbour() {
    let (_tmp, mut db) = setup();
    driven_view(&mut db, "bibles", &[("GEN.1", "Génesis 1")]);
    let toc_id = load(&mut db, DECLARATION);

    let entries = db.with_lifecycle_tx(|tx| resolve_toc(tx.conn(), toc_id)).expect("resolve");
    let missing = leaf(&entries, "GEN.2");
    assert_eq!(missing.unresolved, Some(Unresolved::NoSuchWindow));
    assert!(!missing.is_link(), "it routes nowhere rather than elsewhere");
}

#[test]
fn an_absent_view_is_its_own_reason() {
    let (_tmp, mut db) = setup();
    // No view is created at all.
    let toc_id = load(&mut db, DECLARATION);

    let entries = db.with_lifecycle_tx(|tx| resolve_toc(tx.conn(), toc_id)).expect("resolve");
    for leaf in leaves(&entries) {
        assert_eq!(
            leaf.unresolved,
            Some(Unresolved::NoSuchView),
            "a vanished view is distinguishable from a vanished window"
        );
    }
}

#[test]
fn a_leaf_naming_no_view_says_so() {
    let (_tmp, mut db) = setup();
    driven_view(&mut db, "bibles", &[("GEN.1", "Génesis 1")]);
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
      <list type="toc"><item><list><head>B</head><item corresp="#GEN.1"/></list></item></list>
    </standOff></TEI>"##;
    let toc_id = load(&mut db, xml);

    let entries = db.with_lifecycle_tx(|tx| resolve_toc(tx.conn(), toc_id)).expect("resolve");
    assert_eq!(leaves(&entries)[0].unresolved, Some(Unresolved::NoView));
}

/// PRD REQ-4.1: one TOC, entries routing into two different views.
#[test]
fn entries_of_one_toc_target_two_views() {
    let (_tmp, mut db) = setup();
    driven_view(&mut db, "bibles", &[("GEN.1", "Génesis 1")]);
    driven_view(&mut db, "vulgata", &[("GEN.1", "Genesis I")]);
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
      <list type="toc">
        <item><list><head>Génesis 1</head>
          <item corresp="bibles#GEN.1"/>
          <item corresp="vulgata#GEN.1"/>
        </list></item>
      </list>
    </standOff></TEI>"##;
    let toc_id = load(&mut db, xml);

    let entries = db.with_lifecycle_tx(|tx| resolve_toc(tx.conn(), toc_id)).expect("resolve");
    let resolved: Vec<(&str, &str)> = leaves(&entries)
        .iter()
        .map(|l| (l.view_name.as_deref().unwrap_or(""), l.label.as_str()))
        .collect();
    assert_eq!(
        resolved,
        vec![("bibles", "Génesis 1"), ("vulgata", "Genesis I")],
        "each leaf resolves in the view it names"
    );
    assert!(leaves(&entries).iter().all(|l| l.unresolved.is_none()));
}

/// A window with no `@n` falls back to its id rather than showing
/// nothing.
#[test]
fn a_window_without_a_label_shows_its_id() {
    let (_tmp, mut db) = setup();
    db.with_lifecycle_tx(|tx| {
        let view = tx.conn().query_row(
            "INSERT INTO views (name, label) VALUES ('bibles', 'bibles') RETURNING id",
            [],
            |r| r.get::<_, i64>(0),
        )?;
        view_config::set(
            tx,
            ViewId(view),
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )?;
        tx.conn().execute(
            "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
             VALUES (?1, 'GEN.1', 0, NULL)",
            rusqlite::params![view],
        )?;
        Ok(())
    })
    .expect("view");
    let toc_id = load(&mut db, DECLARATION);

    let entries = db.with_lifecycle_tx(|tx| resolve_toc(tx.conn(), toc_id)).expect("resolve");
    assert_eq!(leaf(&entries, "GEN.1").label, "GEN.1");
}

#[test]
fn a_leaf_own_label_is_shown_instead_of_the_window_label() {
    let (_tmp, mut db) = setup();
    driven_view(&mut db, "bibles", &[("GEN.1", "Génesis 1")]);
    let xml = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
      <list type="toc"><item><list><head>Génesis</head>
        <item corresp="bibles#GEN.1">1</item>
      </list></item></list>
    </standOff></TEI>"##;
    let toc_id = load(&mut db, xml);

    let entries = db.with_lifecycle_tx(|tx| resolve_toc(tx.conn(), toc_id)).expect("resolve");
    assert_eq!(leaf(&entries, "GEN.1").label, "1");
}
