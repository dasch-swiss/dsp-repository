//! `search_index::status`: missing, current, and out of date with the
//! causes named; the publish gate; the stored fingerprint parts; restore,
//! reload and discard dropping the index.

use datei_store_build::ir::db::wipe_project_derived_data_in_conn;
use datei_store_build::ir::search_index::{self, Cause, IndexStatus, Part};
use datei_store_build::ir::search_profile::{SearchProfile, Substitution};
use datei_store_build::ir::view_files::{self, ViewFileKind};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{config_doc, IrDb, IrError, SourceFileId, ViewId, WhitespaceConfig};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;

const PROJECT_ID: &str = "demo";

fn tei(body: &str) -> String {
    format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body></text></TEI>"#)
}

struct Project {
    _dir: TempDir,
    db: IrDb,
    view: ViewId,
    files: Vec<SourceFileId>,
}

/// One split view `view-1` binding `a.xml`, `b.xml` and `c.xml`.
fn project() -> Project {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("Reading").expect("view");
    let mut files = Vec::new();
    for (i, path) in ["a.xml", "b.xml", "c.xml"].into_iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, &tei("<p>Wort</p>"), &ConflictMap::default())
            .expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        files.push(sf);
    }
    db.rebuild_route_map(view).expect("route map");
    Project { _dir: dir, db, view, files }
}

fn build(db: &mut IrDb) {
    search_index::build(db, |_| {}).expect("build");
}

fn status(db: &mut IrDb) -> IndexStatus {
    db.with_lifecycle_tx(|tx| search_index::status(tx.conn())).expect("status")
}

/// The causes of an out-of-date status; panics on any other.
fn causes(db: &mut IrDb) -> Vec<Cause> {
    match status(db) {
        IndexStatus::OutOfDate { causes, .. } => causes,
        other => panic!("expected out of date, got {other:?}"),
    }
}

fn sql(db: &mut IrDb, batch: &str) {
    db.with_lifecycle_tx(|tx| Ok(tx.conn().execute_batch(batch)?)).expect(batch);
}

fn set_profile(db: &mut IrDb, profile: &SearchProfile) {
    db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), profile))
        .expect("profile");
}

fn changed_profile() -> SearchProfile {
    let mut profile = SearchProfile::default_profile();
    profile.substitution.push(Substitution { from: "v".into(), to: "u".into() });
    profile
}

fn view_cause() -> Cause {
    Cause::View { id: 1, name: Some("view-1".into()) }
}

#[test]
fn missing_before_a_build_and_current_after_with_the_counts() {
    let mut p = project();
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
    build(&mut p.db);
    let IndexStatus::Current(index) = status(&mut p.db) else {
        panic!("expected current");
    };
    assert_eq!(
        (index.segment_count, index.row_count, index.term_count, index.cap_count),
        (3, 3, 1, 0)
    );
    assert!(!index.built_at.is_empty());
    assert!(index.diagnostics.is_empty());
}

#[test]
fn the_build_stores_the_fingerprint_parts() {
    let mut p = project();
    build(&mut p.db);
    let (fingerprint, stored) =
        p.db.with_lifecycle_tx(|tx| {
            let fp = search_index::fingerprint(tx.conn())?;
            let stored: Vec<(String, String)> = tx
                .conn()
                .prepare("SELECT part, digest FROM search_index_inputs ORDER BY part")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            Ok((fp, stored))
        })
        .expect("read");
    let names: Vec<Part> = fingerprint.parts.keys().copied().collect();
    let mut expected = vec![
        Part::Engine,
        Part::Profile,
        Part::Realisations,
        Part::Views,
        Part::View(p.view.0),
    ];
    expected.extend(p.files.iter().map(|f| Part::File(f.0)));
    assert_eq!(names, expected);
    let mut parts: Vec<(String, String)> = fingerprint
        .parts
        .iter()
        .map(|(part, digest)| (part.name(), digest.clone()))
        .collect();
    parts.sort();
    assert_eq!(stored, parts);
    for (name, _) in &stored {
        assert_eq!(Part::parse(name).map(|part| part.name()), Some(name.clone()));
    }
}

#[test]
fn a_profile_change_names_the_profile() {
    let mut p = project();
    build(&mut p.db);
    set_profile(&mut p.db, &changed_profile());
    assert_eq!(causes(&mut p.db), [Cause::Profile]);
}

#[test]
fn an_absent_and_an_explicit_default_profile_are_the_same_status() {
    let mut p = project();
    build(&mut p.db);
    set_profile(&mut p.db, &SearchProfile::default_profile());
    assert!(matches!(status(&mut p.db), IndexStatus::Current(_)));
}

#[test]
fn a_segment_elements_change_names_the_view() {
    let mut p = project();
    build(&mut p.db);
    sql(
        &mut p.db,
        "INSERT INTO view_config (view_id, key, value) \
         VALUES (1, 'search.segment_elements', '[\"ab\"]')",
    );
    assert_eq!(causes(&mut p.db), [view_cause()]);
}

#[test]
fn excluding_the_view_names_the_views() {
    let mut p = project();
    build(&mut p.db);
    sql(
        &mut p.db,
        "INSERT INTO view_config (view_id, key, value) VALUES (1, 'search.exclude', 'true')",
    );
    let causes = causes(&mut p.db);
    // The excluded view's part and its files' parts are gone.
    assert_eq!(causes[..2], [Cause::Views, view_cause()]);
    assert!(matches!(causes[2], Cause::Files { .. }), "{causes:?}");
}

#[test]
fn reloading_a_file_with_the_same_bytes_leaves_the_index_missing() {
    let mut p = project();
    build(&mut p.db);
    p.db.load_source_file(p.files[1], &tei("<p>Wort</p>"), &ConflictMap::default())
        .expect("reload");
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
}

#[test]
fn unbinding_a_file_is_out_of_date() {
    let mut p = project();
    build(&mut p.db);
    let (view, sf) = (p.view, p.files[2]);
    p.db.with_lifecycle_tx(|tx| view_files::unbind_file(tx, view, sf, ViewFileKind::Tei))
        .expect("unbind");
    let causes = causes(&mut p.db);
    assert_eq!(causes, [view_cause(), Cause::Files { paths: vec!["c.xml".into()], more: 0 }]);
}

#[test]
fn binding_another_file_is_out_of_date() {
    let mut p = project();
    let sf =
        p.db.register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    p.db.load_source_file(sf, &tei("<p>neu</p>"), &ConflictMap::default())
        .expect("load");
    build(&mut p.db);
    p.db.bind_view_file(p.view, sf, ViewFileKind::Tei, 3).expect("bind");
    let causes = causes(&mut p.db);
    assert_eq!(causes[0], view_cause());
    assert_eq!(causes[1], Cause::Files { paths: vec!["d.xml".into()], more: 0 });
}

#[test]
fn deleting_the_view_is_out_of_date_naming_it_by_id() {
    let mut p = project();
    build(&mut p.db);
    sql(&mut p.db, "DELETE FROM views WHERE id = 1");
    let causes = causes(&mut p.db);
    assert_eq!(causes[..2], [Cause::Views, Cause::View { id: p.view.0, name: None }]);
}

#[test]
fn cause_messages() {
    let five: Vec<String> = (1..=5).map(|i| format!("{i}.xml")).collect();
    for (cause, message) in [
        (Cause::Engine, "search engine changed"),
        (Cause::Profile, "search profile changed"),
        (Cause::Realisations, "realisations changed"),
        (Cause::Views, "views added or removed, or their search inclusion changed"),
        (view_cause(), "view 'view-1' changed"),
        (Cause::View { id: 7, name: None }, "view #7 (removed)"),
        (Cause::Files { paths: vec!["b.xml".into()], more: 0 }, "files changed: b.xml"),
        (
            Cause::Files { paths: five.clone(), more: 2 },
            "files changed: 1.xml, 2.xml, 3.xml, 4.xml, 5.xml and 2 more",
        ),
        (
            Cause::NotLoaded { paths: five, more: 1 },
            "files not loaded: 1.xml, 2.xml, 3.xml, 4.xml, 5.xml and 1 more",
        ),
        (Cause::Unrecorded, "the recorded inputs of the index are incomplete"),
    ] {
        assert_eq!(cause.to_string(), message);
    }
}

#[test]
fn a_saved_whitespace_change_alone_leaves_the_index_current() {
    let mut p = project();
    build(&mut p.db);
    p.db.set_whitespace_config(&WhitespaceConfig { honour_xml_space: false, ..WhitespaceConfig::default() })
        .expect("whitespace");
    let status = status(&mut p.db);
    assert!(matches!(status, IndexStatus::Current(_)), "{status:?}");
}

#[test]
fn with_no_index_a_changed_profile_is_missing() {
    let mut p = project();
    set_profile(&mut p.db, &changed_profile());
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
}

#[test]
fn deleting_a_source_file_drops_the_index() {
    let mut p = project();
    let sf =
        p.db.register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    build(&mut p.db);
    p.db.with_lifecycle_tx(|tx| datei_store_build::ir::db::delete_source_file(tx.conn(), sf))
        .expect("delete");
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
}

#[test]
fn discard_drops_the_index() {
    let mut p = project();
    build(&mut p.db);
    search_index::discard(&mut p.db).expect("discard");
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
}

#[test]
fn restore_drops_the_index() {
    let mut p = project();
    build(&mut p.db);
    let doc =
        p.db.with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
            .expect("export");
    p.db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
}

#[test]
fn reload_drops_the_index() {
    let mut p = project();
    build(&mut p.db);
    p.db.with_lifecycle_tx(|tx| wipe_project_derived_data_in_conn(tx.conn()))
        .expect("wipe");
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
    for &sf in &p.files {
        p.db.load_source_file(sf, &tei("<p>Wort</p>"), &ConflictMap::default())
            .expect("load");
    }
    assert_eq!(status(&mut p.db), IndexStatus::Missing);
}

#[test]
fn a_file_without_content_hash_is_out_of_date_naming_it_and_not_publishable() {
    let mut p = project();
    build(&mut p.db);
    sql(
        &mut p.db,
        "UPDATE source_files SET content_hash = NULL WHERE original_path = 'b.xml'",
    );
    assert_eq!(causes(&mut p.db), [Cause::NotLoaded { paths: vec!["b.xml".into()], more: 0 }]);
    let err =
        p.db.with_lifecycle_tx(|tx| search_index::ensure_publishable(tx.conn()))
            .expect_err("refused");
    assert!(
        matches!(&err, IrError::SearchIndexOutOfDate { causes } if causes.len() == 1),
        "{err:?}"
    );
    assert_eq!(err.to_string(), "the search index is out of date: files not loaded: b.xml");
}

#[test]
fn an_index_built_by_another_engine_version_names_the_engine() {
    let mut p = project();
    build(&mut p.db);
    // The state a build by the previous engine left: another engine digest
    // and so another overall fingerprint.
    sql(
        &mut p.db,
        "UPDATE search_index_inputs SET digest = 'previous' WHERE part = 'engine'; \
         UPDATE search_index_meta SET fingerprint = 'previous', \
             engine_version = engine_version - 1",
    );
    assert_eq!(causes(&mut p.db), [Cause::Engine]);
}

#[test]
fn a_differing_fingerprint_without_a_differing_part_names_the_inputs_incomplete() {
    let mut p = project();
    build(&mut p.db);
    sql(&mut p.db, "UPDATE search_index_meta SET fingerprint = 'other'");
    assert_eq!(causes(&mut p.db), [Cause::Unrecorded]);
}

#[test]
fn ensure_publishable_names_every_cause() {
    let mut p = project();
    p.db.with_lifecycle_tx(|tx| search_index::ensure_publishable(tx.conn()))
        .expect("no index publishes");
    build(&mut p.db);
    p.db.with_lifecycle_tx(|tx| search_index::ensure_publishable(tx.conn()))
        .expect("a current index publishes");
    set_profile(&mut p.db, &changed_profile());
    let err =
        p.db.with_lifecycle_tx(|tx| search_index::ensure_publishable(tx.conn()))
            .expect_err("refused");
    assert_eq!(err.to_string(), "the search index is out of date: search profile changed");
}
