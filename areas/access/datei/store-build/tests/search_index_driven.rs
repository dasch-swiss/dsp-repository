//! `search_index::build` over a `file_driven` view: a string's unit is the
//! set of windows its text lies in, text in no window is counted and not
//! indexed, and the windows' cells are part of the fingerprint.

use datei_store_build::ir::search_index::{self, Cause, Diagnostic, IndexStatus};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{config_doc, driving_file, IrDb, IrError, SourceFileId, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;

fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#)
}

/// A driving file over the witnesses `a.xml` and `b.xml`, one `<linkGrp>`
/// per `(id, children)`.
fn driving(windows: &[(&str, &str)]) -> String {
    let groups: String = windows
        .iter()
        .map(|(id, children)| {
            format!(r##"<linkGrp type="alignment" xml:id="{id}" domains="#wA #wB">{children}</linkGrp>"##)
        })
        .collect();
    format!(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
  <titleStmt><title>D</title></titleStmt>
  <sourceDesc><listWit><witness xml:id="wA"/><witness xml:id="wB"/></listWit></sourceDesc>
</fileDesc></teiHeader><standOff>{groups}</standOff></TEI>"##
    )
}

struct Project {
    _dir: TempDir,
    db: IrDb,
    view: ViewId,
    files: Vec<SourceFileId>,
}

/// A searched `file_driven` view over `a.xml` and `b.xml`, the driving
/// file `windows` loaded.
fn project(a: &str, b: &str, windows: &[(&str, &str)]) -> Project {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )
    })
    .expect("kind");
    let mut files = Vec::new();
    for (i, (path, body)) in [("a.xml", a), ("b.xml", b)].into_iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, &tei(body), &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        files.push(sf);
    }
    load(&mut db, view, windows);
    Project { _dir: dir, db, view, files }
}

fn load(db: &mut IrDb, view: ViewId, windows: &[(&str, &str)]) {
    db.with_lifecycle_tx(|tx| driving_file::load(tx.conn(), view, "d.xml", &driving(windows)))
        .expect("load driving file");
}

/// Per row: its diplomatic tokens, the windows of its unit and of its
/// last unit.
fn rows(db: &mut IrDb) -> Vec<(String, String, String)> {
    db.with_lifecycle_tx(|tx| {
        let windows = |col: &str| {
            format!(
                "(SELECT group_concat(window_id, ' ') FROM (SELECT window_id \
                 FROM search_window_sets w WHERE w.view_id = r.view_id AND w.set_id = r.{col} \
                 ORDER BY window_id))"
            )
        };
        let sql = format!(
            "SELECT s.dipl, {}, {} FROM search_rows r JOIN search_segments s ON s.id = r.id \
             ORDER BY r.id",
            windows("unit"),
            windows("last_unit")
        );
        let mut stmt = tx.conn().prepare(&sql)?;
        let out = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        Ok::<_, IrError>(out)
    })
    .expect("rows")
}

fn row(dipl: &str, unit: &str, last_unit: &str) -> (String, String, String) {
    (dipl.into(), unit.into(), last_unit.into())
}

fn status(db: &mut IrDb) -> IndexStatus {
    db.with_lifecycle_tx(|tx| search_index::status(tx.conn())).expect("status")
}

fn causes(db: &mut IrDb) -> Vec<Cause> {
    match status(db) {
        IndexStatus::OutOfDate { causes, .. } => causes,
        other => panic!("not out of date: {other:?}"),
    }
}

#[test]
fn a_string_s_unit_is_the_set_of_windows_its_text_lies_in() {
    let mut p = project(
        r#"<head>Kopf</head><ab xml:id="v1">eins</ab><ab xml:id="v2">zwei</ab><seg xml:id="n">Notiz</seg>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[
            (
                "w1",
                r##"<ptr xml:id="w1.n" target="a.xml#n"/><link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/><link xml:id="w1.2" target="a.xml#v2 #nil"/>"##,
            ),
            (
                "w2",
                r##"<ptr xml:id="w2.n" target="a.xml#n"/><link xml:id="w2.1" target="a.xml#v2 #nil"/>"##,
            ),
            ("w3", r##"<ptr xml:id="w3.n" target="a.xml#n"/>"##),
        ],
    );
    let report = search_index::build(&mut p.db, |_| {}).expect("build");

    assert_eq!(
        rows(&mut p.db),
        [
            row("eins", "w1", "w1"),
            row("zwei", "w1 w2", "w1 w2"),
            row("notiz", "w1 w2 w3", "w1 w2 w3"),
            row("uno", "w1", "w1"),
        ]
    );
    assert_eq!(
        report.diagnostics,
        [Diagnostic::OutsideWindows { view_id: p.view, view: "view-1".into(), nodes: 1 }]
    );
    assert_eq!(report.diagnostics[0].message(), "1 text nodes lie in no window");
    let unknown: i64 =
        p.db.with_lifecycle_tx(|tx| {
            Ok::<_, IrError>(tx.conn().query_row(
                "SELECT count(*) FROM search_rows r WHERE NOT EXISTS (SELECT 1 \
                 FROM search_window_sets w WHERE w.view_id = r.view_id AND w.set_id = r.unit) \
                 OR NOT EXISTS (SELECT 1 FROM search_window_sets w \
                 WHERE w.view_id = r.view_id AND w.set_id = r.last_unit)",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("count");
    assert_eq!(unknown, 0, "every unit names a stored window set");
}

#[test]
fn nested_and_overlapping_cells_give_a_node_every_window_around_it() {
    let mut p = project(
        r#"<div xml:id="d"><ab xml:id="v1">eins</ab><ab xml:id="v2">zwei</ab></div>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[
            ("w1", r##"<ptr xml:id="w1.d" target="a.xml#d"/>"##),
            ("w2", r##"<link xml:id="w2.1" target="a.xml#v2 b.xml#v1"/>"##),
            ("w3", r##"<ptr xml:id="w3.d" target="a.xml#d"/>"##),
        ],
    );
    search_index::build(&mut p.db, |_| {}).expect("build");
    assert_eq!(
        rows(&mut p.db),
        [
            row("eins", "w1 w3", "w1 w3"),
            row("zwei", "w1 w2 w3", "w1 w2 w3"),
            row("uno", "w2", "w2"),
        ]
    );
}

/// A window boundary inside a paragraph ends the string at the next token
/// boundary; the token crossing it lies in the next window too.
#[test]
fn a_window_boundary_ends_the_string_at_the_token_boundary() {
    let mut p = project(
        r#"<ab><seg xml:id="s1">eins zw</seg><seg xml:id="s2">ei drei</seg></ab>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[
            ("w1", r##"<ptr xml:id="w1.s" target="a.xml#s1"/>"##),
            ("w2", r##"<ptr xml:id="w2.s" target="a.xml#s2"/>"##),
        ],
    );
    search_index::build(&mut p.db, |_| {}).expect("build");
    assert_eq!(rows(&mut p.db), [row("eins zwei", "w1", "w2"), row("drei", "w2", "w2")]);
}

#[test]
fn reloading_the_same_driving_file_leaves_the_index_current() {
    let windows = [("w1", r##"<link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>"##)];
    let mut p = project(r#"<ab xml:id="v1">eins</ab>"#, r#"<ab xml:id="v1">uno</ab>"#, &windows);
    search_index::build(&mut p.db, |_| {}).expect("build");
    load(&mut p.db, p.view, &windows);
    assert!(matches!(status(&mut p.db), IndexStatus::Current(_)), "{:?}", status(&mut p.db));
}

#[test]
fn a_changed_cell_makes_the_index_out_of_date_and_stops_publish() {
    let mut p = project(
        r#"<ab xml:id="v1">eins</ab><ab xml:id="v2">zwei</ab>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[("w1", r##"<link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>"##)],
    );
    search_index::build(&mut p.db, |_| {}).expect("build");
    load(
        &mut p.db,
        p.view,
        &[("w1", r##"<link xml:id="w1.1" target="a.xml#v2 b.xml#v1"/>"##)],
    );
    assert_eq!(causes(&mut p.db), [Cause::View { id: p.view.0, name: Some("view-1".into()) }]);
    let err =
        p.db.with_lifecycle_tx(|tx| search_index::ensure_publishable(tx.conn()))
            .expect_err("refused");
    assert!(matches!(err, IrError::SearchIndexOutOfDate { .. }), "{err}");
}

#[test]
fn a_reloaded_witness_leaves_the_index_missing() {
    let mut p = project(
        r#"<ab xml:id="v1">eins</ab>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[("w1", r##"<link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>"##)],
    );
    search_index::build(&mut p.db, |_| {}).expect("build");
    p.db.load_source_file(p.files[1], &tei(r#"<ab xml:id="v1">una</ab>"#), &ConflictMap::default())
        .expect("reload");
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
}

#[test]
fn a_restore_drops_the_index() {
    let mut p = project(
        r#"<ab xml:id="v1">eins</ab>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[("w1", r##"<link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>"##)],
    );
    search_index::build(&mut p.db, |_| {}).expect("build");
    let doc =
        p.db.with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), "demo"))
            .expect("export");
    p.db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, "demo", &doc))
        .expect("apply");
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
}

fn outside_count(report: &search_index::BuildReport) -> u64 {
    report
        .diagnostics
        .iter()
        .map(|d| match d {
            Diagnostic::OutsideWindows { nodes, .. } => *nodes,
            _ => 0,
        })
        .sum()
}

/// An element in no window keeps its rule for the windows inside it: an
/// omitted note is skipped, a variant point starting in no window is not
/// indexed but counted, and a segment element anchors its cells' text.
#[test]
fn an_element_in_no_window_keeps_its_rule() {
    let mut p = project(
        r#"<div><note>Anmerkung</note><app><lem>alt</lem><rdg>neu</rdg></app><p xml:id="p">vor <seg xml:id="s">eins</seg> nach</p></div>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[("w1", r##"<link xml:id="w1.1" target="a.xml#s b.xml#v1"/>"##)],
    );
    let report = search_index::build(&mut p.db, |_| {}).expect("build");
    assert_eq!(rows(&mut p.db), [row("eins", "w1", "w1"), row("uno", "w1", "w1")]);
    // alt, neu, vor, nach
    assert_eq!(outside_count(&report), 4);
    let anchor: Option<String> =
        p.db.with_lifecycle_tx(|tx| {
            Ok::<_, IrError>(tx.conn().query_row(
                "SELECT n.xml_id FROM search_segments s JOIN nodes n ON n.id = s.anchor_node_id \
                 WHERE s.dipl = 'eins'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("anchor");
    assert_eq!(anchor.as_deref(), Some("p"));
}

/// Only text in `front` and `body` counts as lying in no window.
#[test]
fn text_in_back_is_not_counted_as_outside() {
    let mut p = project(
        r#"<ab xml:id="v1">eins</ab><ab>ohne</ab></body><back><p>hinten</p></back><body>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[("w1", r##"<link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>"##)],
    );
    let report = search_index::build(&mut p.db, |_| {}).expect("build");
    assert_eq!(outside_count(&report), 1);
}

/// An omitted element in another window inside a string contributes
/// nothing, so it does not end the string.
#[test]
fn an_omitted_element_in_another_window_does_not_split_the_string() {
    let mut p = project(
        r#"<ab xml:id="v1">eins <note xml:id="n">Notiz</note> zwei</ab>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[
            ("w1", r##"<link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>"##),
            ("w2", r##"<ptr xml:id="w2.n" target="a.xml#n"/>"##),
        ],
    );
    search_index::build(&mut p.db, |_| {}).expect("build");
    assert_eq!(rows(&mut p.db), [row("eins zwei", "w1", "w1"), row("uno", "w1", "w1")]);
}

/// A string's unit is that of its first character the tokenizer keeps.
#[test]
fn a_string_s_unit_is_that_of_its_first_kept_character() {
    let mut p = project(
        "<ab><seg xml:id=\"s1\">\u{200B}</seg><seg xml:id=\"s2\">eins</seg></ab>",
        r#"<ab xml:id="v1">uno</ab>"#,
        &[
            ("w1", r##"<ptr xml:id="w1.s" target="a.xml#s1"/>"##),
            (
                "w2",
                r##"<ptr xml:id="w2.s" target="a.xml#s2"/><link xml:id="w2.1" target="#nil b.xml#v1"/>"##,
            ),
        ],
    );
    search_index::build(&mut p.db, |_| {}).expect("build");
    assert_eq!(rows(&mut p.db), [row("eins", "w2", "w2"), row("uno", "w2", "w2")]);
}

/// One window set has one id across the files of a view.
#[test]
fn a_window_set_has_one_id_across_the_files_of_a_view() {
    let mut p = project(
        r#"<ab xml:id="v1">eins</ab>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[("w1", r##"<link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>"##)],
    );
    search_index::build(&mut p.db, |_| {}).expect("build");
    let units: Vec<i64> =
        p.db.with_lifecycle_tx(|tx| {
            let mut stmt = tx.conn().prepare("SELECT unit FROM search_rows ORDER BY id")?;
            let out = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok::<_, IrError>(out)
        })
        .expect("units");
    assert_eq!(units, [0, 0]);
}

/// A whole view beside a driven view keeps its own units; the window sets
/// and their diagnostic belong to the driven view.
#[test]
fn a_whole_view_beside_a_driven_view_keeps_its_units() {
    let mut p = project(
        r#"<ab xml:id="v1">eins</ab><ab>zwei</ab>"#,
        r#"<ab xml:id="v1">uno</ab>"#,
        &[("w1", r##"<link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>"##)],
    );
    let plain = p.db.ensure_view("plain").expect("view");
    p.db.bind_view_file(plain, p.files[0], ViewFileKind::Tei, 0).expect("bind");
    p.db.with_lifecycle_tx(|tx| {
        Ok::<_, IrError>(tx.conn().execute(
            "UPDATE view_config SET value = 'none' WHERE view_id = ?1 AND key = 'view.chunking'",
            [plain.0],
        )?)
    })
    .expect("whole");
    p.db.rebuild_route_map(plain).expect("route map");

    let report = search_index::build(&mut p.db, |_| {}).expect("build");
    let plain_rows: Vec<(String, i64)> =
        p.db.with_lifecycle_tx(|tx| {
            let mut stmt = tx.conn().prepare(
                "SELECT s.dipl, r.unit FROM search_rows r JOIN search_segments s ON s.id = r.id \
                 WHERE r.view_id = ?1 ORDER BY r.id",
            )?;
            let out = stmt
                .query_map([plain.0], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            Ok::<_, IrError>(out)
        })
        .expect("rows");
    assert_eq!(plain_rows, [("eins".into(), 0), ("zwei".into(), 0)]);
    let set_views: Vec<i64> =
        p.db.with_lifecycle_tx(|tx| {
            let mut stmt = tx.conn().prepare("SELECT DISTINCT view_id FROM search_window_sets")?;
            let out = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok::<_, IrError>(out)
        })
        .expect("set views");
    assert_eq!(set_views, [p.view.0]);
    assert_eq!(
        report.diagnostics,
        [Diagnostic::OutsideWindows { view_id: p.view, view: "view-1".into(), nodes: 1 }]
    );
}

/// A window's label is read where it is shown, so relabelling it keeps
/// the index current.
#[test]
fn relabelling_a_window_leaves_the_index_current() {
    let link = r##"<link xml:id="w1.1" target="a.xml#v1 b.xml#v1"/>"##;
    let mut p = project(r#"<ab xml:id="v1">eins</ab>"#, r#"<ab xml:id="v1">uno</ab>"#, &[("w1", link)]);
    search_index::build(&mut p.db, |_| {}).expect("build");
    let relabelled = driving(&[("w1", link)]).replace(r#"xml:id="w1""#, r#"xml:id="w1" n="Eins""#);
    p.db.with_lifecycle_tx(|tx| driving_file::load(tx.conn(), p.view, "d.xml", &relabelled))
        .expect("reload");
    assert!(matches!(status(&mut p.db), IndexStatus::Current(_)), "{:?}", status(&mut p.db));
}
