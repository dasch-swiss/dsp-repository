//! The materialised axis must equal the derived one.
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use tempfile::TempDir;

/// A driven view built entirely from strings.
///
/// Deliberately not the Parzival corpus: `testcorpora/generators/out/`
/// is gitignored by design — the generators' README says "generated
/// output, not versioned, regenerate it" — so a test that reads a
/// driving file from there passes on a machine that has run the
/// generator and fails on a clean checkout, which is exactly what it
/// did on CI while passing locally.
///
/// The axis is a property of `@domains` across windows, and that needs
/// no real corpus to exercise: four witnesses over two windows prove
/// the same thing the 60-alignment corpus did, in milliseconds, on any
/// checkout.
fn seed(windows: &[(&str, &[&str])]) -> (TempDir, IrDb, ViewId) {
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join("x.sqlite")).unwrap();
    let view = db.ensure_view("driven").unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .unwrap();

    // One file, one paragraph per link target the windows below need.
    let targets: usize = windows.iter().map(|(_, cols)| cols.len()).sum();
    let paras: String = (1..=targets).map(|i| format!("<p xml:id=\"p{i}\">t{i}</p>")).collect();
    let tei = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <TEI xmlns=\"http://www.tei-c.org/ns/1.0\"><text><body>{paras}</body></text></TEI>"
    );
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w/a.xml").unwrap(),
            "w/a.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, &tei, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();

    db.with_lifecycle_tx(|tx| {
        datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", &driving_file(windows))
    })
    .unwrap();
    (dir, db, view)
}

/// A driving file declaring the given windows, each with its own
/// `@domains` order. Every witness named anywhere is declared once.
fn driving_file(windows: &[(&str, &[&str])]) -> String {
    let mut wits: Vec<&str> = Vec::new();
    for (_, cols) in windows {
        for c in *cols {
            if !wits.contains(c) {
                wits.push(c);
            }
        }
    }
    let list: String = wits.iter().map(|w| format!("<witness xml:id=\"{w}\">{w}</witness>")).collect();

    let mut groups = String::new();
    let mut p = 1;
    for (wid, cols) in windows {
        let domains: Vec<String> = cols.iter().map(|c| format!("#{c}")).collect();
        let targets: Vec<String> = cols
            .iter()
            .map(|_| {
                let t = format!("w/a.xml#p{p}");
                p += 1;
                t
            })
            .collect();
        groups.push_str(&format!(
            "<linkGrp xml:id=\"{wid}\" domains=\"{}\">\
             <link xml:id=\"{wid}.1\" target=\"{}\"/></linkGrp>",
            domains.join(" "),
            targets.join(" ")
        ));
    }

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <TEI xmlns=\"http://www.tei-c.org/ns/1.0\"><teiHeader><fileDesc>\
         <sourceDesc><listWit>{list}</listWit></sourceDesc>\
         </fileDesc></teiHeader><standOff>{groups}</standOff></TEI>"
    )
}

/// The derived axis, exactly as `union_axis` computed it before this
/// table existed: stream every window's columns in declaration order
/// and keep each column's first sighting.
fn derived(db: &mut IrDb, view: ViewId) -> Vec<String> {
    db.with_lifecycle_tx(|tx| {
        let mut st = tx.conn().prepare(
            "SELECT c.col_id FROM driven_column c \
             JOIN driven_window w ON w.view_id = c.view_id AND w.window_id = c.window_id \
             WHERE c.view_id = ?1 ORDER BY w.window_idx, c.sort_index",
        )?;
        let rows = st.query_map(rusqlite::params![view.0], |r| r.get::<_, String>(0))?;
        let mut seen = std::collections::HashSet::new();
        let mut axis = Vec::new();
        for r in rows {
            let c = r?;
            if seen.insert(c.clone()) {
                axis.push(c);
            }
        }
        Ok::<_, IrError>(axis)
    })
    .unwrap()
}

fn stored(db: &mut IrDb, view: ViewId) -> Vec<String> {
    db.with_lifecycle_tx(|tx| {
        let mut st = tx
            .conn()
            .prepare("SELECT col_id FROM driven_axis WHERE view_id = ?1 ORDER BY axis_index")?;
        let rows = st.query_map(rusqlite::params![view.0], |r| r.get::<_, String>(0))?;
        Ok::<_, IrError>(rows.collect::<Result<Vec<_>, _>>()?)
    })
    .unwrap()
}

#[test]
fn the_stored_axis_equals_the_derived_one() {
    // Four witnesses over two windows, the second declaring a subset —
    // the shape a real alignment has, without needing one on disk.
    let (_d, mut db, view) = seed(&[("w1", &["wD", "wm", "wG", "wT"]), ("w2", &["wD", "wG"])]);
    let (a, b) = (derived(&mut db, view), stored(&mut db, view));
    assert!(!b.is_empty(), "the axis must be materialised at load");
    assert_eq!(a, b, "stored axis must equal the derived one");
}

/// A reload rewrites the axis rather than appending to it — the table
/// has a UNIQUE index on (view_id, col_id), so a stale row would make
/// the second load fail outright.
#[test]
fn a_reload_replaces_the_axis() {
    let windows: &[(&str, &[&str])] = &[("w1", &["wD", "wm", "wG", "wT"]), ("w2", &["wD", "wG"])];
    let (_d, mut db, view) = seed(windows);
    let first = stored(&mut db, view);

    // The same file again: `driven_axis` has a UNIQUE index on
    // (view_id, col_id), so a stale entry would make this fail outright.
    let xml = driving_file(windows);
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", &xml))
        .expect("a reload must not collide with the previous axis");

    assert_eq!(stored(&mut db, view), first, "the same file gives the same axis");
    assert_eq!(derived(&mut db, view), first);
}

/// The case the `MIN`-based query could get wrong.
///
/// `ROW_NUMBER() OVER (ORDER BY MIN(window_idx), MIN(sort_index))` is
/// not literally "first appearance": a column's lowest `sort_index`
/// can come from a *different* window than its lowest `window_idx`.
/// This builds a file where that is true — window 0 declares `#wB #wC`
/// and window 1 declares `#wA #wB` — so `wA` has `MIN(window_idx) = 1,
/// MIN(sort_index) = 0` while `wC` has `MIN(window_idx) = 0,
/// MIN(sort_index) = 1`. First appearance is B, C, A.
#[test]
fn the_stored_axis_agrees_where_windows_declare_different_orders() {
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join("x.sqlite")).unwrap();
    let view = db.ensure_view("driven").unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .unwrap();

    let tei = r#"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p xml:id="p1">one</p><p xml:id="p2">two</p>
<p xml:id="p3">three</p><p xml:id="p4">four</p>
</body></text></TEI>"#;
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w/a.xml").unwrap(),
            "w/a.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, tei, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();

    // Window 0: B, C. Window 1: A, B. First appearance is B, C, A —
    // which `MIN(window_idx), MIN(sort_index)` must also produce.
    let driving = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
<sourceDesc><listWit>
<witness xml:id="wA">A</witness><witness xml:id="wB">B</witness>
<witness xml:id="wC">C</witness>
</listWit></sourceDesc></fileDesc></teiHeader>
<standOff>
<linkGrp xml:id="win0" domains="#wB #wC">
<link xml:id="l0" target="w/a.xml#p1 w/a.xml#p2"/>
</linkGrp>
<linkGrp xml:id="win1" domains="#wA #wB">
<link xml:id="l1" target="w/a.xml#p3 w/a.xml#p4"/>
</linkGrp>
</standOff></TEI>"##;
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", driving))
        .unwrap();

    let d = derived(&mut db, view);
    assert_eq!(d, vec!["wB", "wC", "wA"], "first appearance across windows");
    assert_eq!(stored(&mut db, view), d, "the stored axis must agree");
}

/// The case a `MIN(window_idx), MIN(sort_index)` pair gets wrong.
///
/// Those two aggregates can come from **different windows**. Window 0
/// declares `#wB #wA`; window 1 declares `#wA` alone. Then wA takes its
/// `MIN(window_idx) = 0` from window 0 and its `MIN(sort_index) = 0`
/// from window 1, tying with wB at `(0, 0)` — when wB plainly appears
/// first. Only a single composite `MIN(window_idx, sort_index)` keeps
/// both halves from the one row that is the first sighting.
///
/// `tests/driving_file_report.rs` caught this on a real driving file after the
/// first implementation shipped; this is the same shape, pinned where
/// the axis itself is tested.
#[test]
fn the_axis_is_not_two_independent_minimums() {
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join("x.sqlite")).unwrap();
    let view = db.ensure_view("driven").unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .unwrap();

    let tei = r#"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p xml:id="p1">one</p><p xml:id="p2">two</p><p xml:id="p3">three</p>
</body></text></TEI>"#;
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("w/a.xml").unwrap(),
            "w/a.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, tei, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();

    let driving = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
<sourceDesc><listWit>
<witness xml:id="wA">A</witness><witness xml:id="wB">B</witness>
</listWit></sourceDesc></fileDesc></teiHeader>
<standOff>
<linkGrp xml:id="win0" domains="#wB #wA">
<link xml:id="l0" target="w/a.xml#p1 w/a.xml#p2"/>
</linkGrp>
<linkGrp xml:id="win1" domains="#wA">
<link xml:id="l1" target="w/a.xml#p3"/>
</linkGrp>
</standOff></TEI>"##;
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", driving))
        .unwrap();

    let d = derived(&mut db, view);
    assert_eq!(d, vec!["wB", "wA"], "window 0 declares wB first");
    assert_eq!(
        stored(&mut db, view),
        d,
        "two independent MINs tie wA with wB at (0, 0) and pick the wrong order"
    );
}
