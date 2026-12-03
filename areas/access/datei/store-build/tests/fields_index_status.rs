//! `fields_index::status`: missing, current, and out of date with the
//! causes named; the publish gate; the stored fingerprint parts; the build's
//! problems; restore and reload dropping the values.

use datei_store_build::ir::db::wipe_project_derived_data_in_conn;
use datei_store_build::ir::fields_index::{self, Cause, FieldsStatus, Part};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{config_doc, IrDb, IrError, SourceFileId, ViewId, WhitespaceConfig};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;

const PROJECT_ID: &str = "demo";

const NAME_FIELD: &str = r#"{"id":"name","name":"Name","type":"text","element":"persName",
    "value":"text","collation":"de","filterable":true,"sortable":true,"shown":true}"#;
const DATE_FIELD: &str = r#"{"id":"date","name":"Date","type":"date","element":"date",
    "value":{"attribute":"when"},"filterable":true,"sortable":false,"shown":true}"#;

fn fields(defs: &[&str]) -> String {
    format!("[{}]", defs.join(","))
}

/// A file with a name and a date.
fn tei(name: &str, when: &str) -> String {
    format!(
        r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body><p><persName>{name}</persName><date when="{when}"/></p></body></text></TEI>"#
    )
}

struct Project {
    _dir: TempDir,
    db: IrDb,
    view: ViewId,
    files: Vec<SourceFileId>,
}

/// One view `view-1` with the name and the date field, one unit per file
/// (`a.xml`, `b.xml`, `c.xml`), shown in the order c, a, b; and a view
/// `other` binding `a.xml` without fields.
fn project() -> Project {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("Reading").expect("view");
    let other = db.ensure_view("Other").expect("view");
    let mut files = Vec::new();
    for (i, (path, name, when)) in [
        ("a.xml", "Anna", "1520-03-04"),
        ("b.xml", "Berta", "1530"),
        ("c.xml", "Clara", "1510-01"),
    ]
    .into_iter()
    .enumerate()
    {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, &tei(name, when), &ConflictMap::default())
            .expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        files.push(sf);
    }
    db.bind_view_file(other, files[0], ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route map");
    db.rebuild_route_map(other).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.materialise_layer_b_identity(other).expect("layer b");
    let mut p = Project { _dir: dir, db, view, files };
    set_fields(&mut p, &fields(&[NAME_FIELD, DATE_FIELD]));
    sql(
        &mut p.db,
        &format!(
            "UPDATE chunk_orders SET order_index = (order_index + 1) % 3 WHERE view_id = {}",
            view.0
        ),
    );
    p
}

fn set_fields(p: &mut Project, json: &str) {
    config(p, "finder.fields", json);
}

fn config(p: &mut Project, key: &str, value: &str) {
    let view = p.view.0;
    p.db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3) \
             ON CONFLICT (view_id, key) DO UPDATE SET value = excluded.value",
            rusqlite::params![view, key, value],
        )?;
        Ok(())
    })
    .expect("config");
}

fn build(db: &mut IrDb) -> fields_index::BuildReport {
    fields_index::build(db, |_| {}).expect("build")
}

fn status(db: &mut IrDb) -> FieldsStatus {
    db.with_lifecycle_tx(|tx| fields_index::status(tx.conn())).expect("status")
}

/// The causes of an out-of-date status; panics on any other.
fn causes(db: &mut IrDb) -> Vec<Cause> {
    match status(db) {
        FieldsStatus::OutOfDate { causes, .. } => causes,
        other => panic!("expected out of date, got {other:?}"),
    }
}

fn sql(db: &mut IrDb, batch: &str) {
    db.with_lifecycle_tx(|tx| Ok(tx.conn().execute_batch(batch)?)).expect(batch);
}

fn count(db: &mut IrDb, table: &str) -> i64 {
    db.with_lifecycle_tx(|tx| {
        Ok(tx
            .conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?)
    })
    .expect("count")
}

fn view_cause(f: fn(i64, Option<String>) -> Cause) -> Cause {
    f(1, Some("view-1".into()))
}

#[test]
fn missing_before_a_build_and_current_after_with_the_rows() {
    let mut p = project();
    assert_eq!(status(&mut p.db), FieldsStatus::Missing);
    let report = build(&mut p.db);
    assert_eq!((report.views, report.rows), (1, 6));
    assert!(report.problems.is_empty() && report.more_problems == 0);
    let FieldsStatus::Current(built) = status(&mut p.db) else {
        panic!("expected current");
    };
    assert!(!built.built_at.is_empty());
    assert_eq!(count(&mut p.db, "field_values"), 6);
}

#[test]
fn the_build_stores_the_fingerprint_parts_of_the_views_with_fields_only() {
    let mut p = project();
    build(&mut p.db);
    let (fingerprint, stored) =
        p.db.with_lifecycle_tx(|tx| {
            let fp = fields_index::fingerprint(tx.conn())?;
            let stored: Vec<(String, String)> = tx
                .conn()
                .prepare("SELECT part, digest FROM field_inputs ORDER BY part")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            Ok((fp, stored))
        })
        .expect("read");
    let v = p.view.0;
    let mut expected = vec![
        Part::Engine,
        Part::Fields(v),
        Part::Units(v),
        Part::Labels(v),
        Part::Orders(v),
    ];
    expected.extend(p.files.iter().map(|f| Part::File(f.0)));
    assert_eq!(fingerprint.parts.keys().copied().collect::<Vec<_>>(), expected);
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
fn a_definition_change_names_the_fields_of_the_view() {
    let mut p = project();
    build(&mut p.db);
    let changed = NAME_FIELD.replace(r#""element":"persName""#, r#""element":"name""#);
    set_fields(&mut p, &fields(&[&changed, DATE_FIELD]));
    assert_eq!(causes(&mut p.db), [view_cause(|id, name| Cause::Fields { id, name })]);
}

#[test]
fn a_regex_change_names_the_fields_of_the_view() {
    let mut p = project();
    build(&mut p.db);
    let changed = NAME_FIELD.replace(r#""value":"text""#, r#""value":"text","regex":"^(.)""#);
    set_fields(&mut p, &fields(&[&changed, DATE_FIELD]));
    assert_eq!(causes(&mut p.db), [view_cause(|id, name| Cause::Fields { id, name })]);
}

#[test]
fn a_view_whitespace_rule_change_names_the_fields_of_the_view() {
    let mut p = project();
    build(&mut p.db);
    config(&mut p, "whitespace.rules", r#"[{"after":"tei-lb"}]"#);
    assert_eq!(causes(&mut p.db), [view_cause(|id, name| Cause::Fields { id, name })]);
}

#[test]
fn a_relabel_names_the_labels() {
    let mut p = project();
    build(&mut p.db);
    sql(
        &mut p.db,
        "UPDATE chunk_labels SET label = 'Renamed' WHERE view_id = 1 AND root_node_id = \
         (SELECT min(root_node_id) FROM chunk_labels WHERE view_id = 1)",
    );
    assert_eq!(causes(&mut p.db), [view_cause(|id, name| Cause::Labels { id, name })]);
}

#[test]
fn a_reorder_names_the_orders() {
    let mut p = project();
    build(&mut p.db);
    sql(
        &mut p.db,
        "UPDATE chunk_orders SET order_index = 2 - order_index WHERE view_id = 1",
    );
    assert_eq!(causes(&mut p.db), [view_cause(|id, name| Cause::Orders { id, name })]);
}

#[test]
fn a_route_map_change_names_the_units() {
    let mut p = project();
    build(&mut p.db);
    sql(
        &mut p.db,
        "UPDATE route_map SET doc_order_end = doc_order_end - 1 \
         WHERE view_id = 1 AND chunk_idx = 0",
    );
    assert_eq!(causes(&mut p.db), [view_cause(|id, name| Cause::Units { id, name })]);
}

#[test]
fn reloading_a_file_with_the_same_bytes_leaves_the_fields_missing() {
    let mut p = project();
    build(&mut p.db);
    p.db.load_source_file(p.files[1], &tei("Berta", "1530"), &ConflictMap::default())
        .expect("reload");
    assert!(matches!(status(&mut p.db), FieldsStatus::Missing), "{:?}", status(&mut p.db));
}

#[test]
fn a_file_without_content_hash_names_it_and_is_not_publishable() {
    let mut p = project();
    build(&mut p.db);
    sql(
        &mut p.db,
        "UPDATE source_files SET content_hash = NULL WHERE original_path = 'b.xml'",
    );
    assert_eq!(causes(&mut p.db), [Cause::NotLoaded { paths: vec!["b.xml".into()], more: 0 }]);
    let err =
        p.db.with_lifecycle_tx(|tx| fields_index::ensure_publishable(tx.conn()))
            .expect_err("refused");
    assert!(
        matches!(&err, IrError::FieldsOutOfDate { causes } if causes.len() == 1),
        "{err:?}"
    );
    assert_eq!(err.to_string(), "the field values are out of date: files not loaded: b.xml");
}

#[test]
fn a_saved_whitespace_change_alone_leaves_the_values_current() {
    let mut p = project();
    build(&mut p.db);
    p.db.set_whitespace_config(&WhitespaceConfig { honour_xml_space: false, ..WhitespaceConfig::default() })
        .expect("whitespace");
    assert!(matches!(status(&mut p.db), FieldsStatus::Current(_)));
}

#[test]
fn a_label_page_size_name_or_flag_change_keeps_the_values_current() {
    let mut p = project();
    build(&mut p.db);
    config(&mut p, "finder.label", "Find a person");
    config(&mut p, "finder.page_size", "25");
    let changed = NAME_FIELD
        .replace(r#""name":"Name""#, r#""name":"Person""#)
        .replace(r#""shown":true"#, r#""shown":false"#)
        .replace(r#""collation":"de""#, r#""collation":"fr""#);
    set_fields(&mut p, &fields(&[&changed, DATE_FIELD]));
    assert!(matches!(status(&mut p.db), FieldsStatus::Current(_)));
    // The order of the definitions is no input either.
    set_fields(&mut p, &fields(&[DATE_FIELD, &changed]));
    assert!(matches!(status(&mut p.db), FieldsStatus::Current(_)));
}

#[test]
fn a_stored_searchable_loads_and_is_named_by_the_check() {
    let mut p = project();
    let stored = NAME_FIELD.replace(r#""filterable""#, r#""searchable":true,"filterable""#);
    set_fields(&mut p, &fields(&[&stored, DATE_FIELD]));
    let view = p.view;
    let loaded =
        p.db.with_lifecycle_tx(|tx| datei_store_build::ir::view_config::resolve_finder_fields(tx.conn(), view))
            .expect("a stored searchable is accepted");
    assert_eq!(loaded.len(), 2);
    let lines =
        p.db.with_lifecycle_tx(|tx| datei_store_build::ir::view_config::searchable_flags(tx.conn()))
            .expect("check");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("finder field 'name'"), "{lines:?}");
    assert!(lines[0].contains("carries `searchable`"), "{lines:?}");
}

#[test]
fn removing_every_field_is_out_of_date() {
    let mut p = project();
    build(&mut p.db);
    set_fields(&mut p, "[]");
    let causes = causes(&mut p.db);
    assert_eq!(causes[0], view_cause(|id, name| Cause::Fields { id, name }));
}

#[test]
fn the_publish_check_refuses_out_of_date_values_and_passes_missing_and_current() {
    let mut p = project();
    let ensure = |db: &mut IrDb| db.with_lifecycle_tx(|tx| fields_index::ensure_publishable(tx.conn()));
    ensure(&mut p.db).expect("missing passes");
    build(&mut p.db);
    ensure(&mut p.db).expect("current passes");
    sql(&mut p.db, "UPDATE chunk_labels SET label = 'Renamed' WHERE view_id = 1");
    let err = ensure(&mut p.db).expect_err("refused");
    assert_eq!(
        err.to_string(),
        "the field values are out of date: unit labels of view 'view-1' changed"
    );
}

#[test]
fn cause_messages() {
    let named = Some("view-1".to_string());
    for (cause, message) in [
        (Cause::Engine, "field engine changed"),
        (Cause::Fields { id: 1, name: named.clone() }, "fields of view 'view-1' changed"),
        (Cause::Units { id: 1, name: named.clone() }, "units of view 'view-1' changed"),
        (Cause::Orders { id: 1, name: None }, "unit order of view #1 (removed)"),
        (
            Cause::Files { paths: vec!["a.xml".into(), "b.xml".into()], more: 3 },
            "files changed: a.xml, b.xml and 3 more",
        ),
        (Cause::Unrecorded, "the recorded inputs of the fields are incomplete"),
    ] {
        assert_eq!(cause.to_string(), message);
    }
}

#[test]
fn an_engine_version_not_recorded_names_the_engine() {
    let mut p = project();
    build(&mut p.db);
    sql(
        &mut p.db,
        "UPDATE field_inputs SET digest = 'x' WHERE part = 'engine'; \
         UPDATE field_meta SET fingerprint = 'x'",
    );
    assert_eq!(causes(&mut p.db), [Cause::Engine]);
}

#[test]
fn a_differing_fingerprint_without_a_differing_part_names_the_inputs_incomplete() {
    let mut p = project();
    build(&mut p.db);
    sql(&mut p.db, "UPDATE field_meta SET fingerprint = 'x'");
    assert_eq!(causes(&mut p.db), [Cause::Unrecorded]);
}

#[test]
fn values_that_do_not_parse_are_reported_and_leave_the_status_current() {
    let mut p = project();
    let number = r#"{"id":"num","name":"Number","type":"number","element":"persName",
        "value":"text","filterable":true,"sortable":false,"shown":true}"#;
    set_fields(&mut p, &fields(&[number]));
    let report = build(&mut p.db);
    assert_eq!(report.rows, 0);
    assert_eq!(report.more_problems, 0);
    let listed: Vec<String> = report.problems.iter().map(ToString::to_string).collect();
    assert_eq!(listed.len(), 3, "{listed:?}");
    assert!(
        listed.iter().all(|l| l.contains("view 'view-1'") && l.contains("field 'num'")),
        "{listed:?}"
    );
    assert!(matches!(status(&mut p.db), FieldsStatus::Current(_)));
}

#[test]
fn a_file_without_content_hash_refuses_the_build() {
    let mut p = project();
    sql(
        &mut p.db,
        "UPDATE source_files SET content_hash = NULL WHERE original_path = 'b.xml'",
    );
    let err = fields_index::build(&mut p.db, |_| {}).expect_err("refused");
    assert!(
        matches!(&err, IrError::FieldsSourceNotLoaded { path } if path == "b.xml"),
        "{err:?}"
    );
    assert_eq!(count(&mut p.db, "field_meta"), 0);
}

#[test]
fn progress_names_each_view_with_fields() {
    let mut p = project();
    let mut seen = Vec::new();
    fields_index::build(&mut p.db, |view| seen.push(view.to_string())).expect("build");
    assert_eq!(seen, ["view-1"]);
}

#[test]
fn restore_drops_the_values() {
    let mut p = project();
    build(&mut p.db);
    let doc =
        p.db.with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
            .expect("export");
    p.db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    assert_eq!(status(&mut p.db), FieldsStatus::Missing);
    assert_eq!(count(&mut p.db, "field_values"), 0);
    assert_eq!(count(&mut p.db, "field_inputs"), 0);
}

#[test]
fn reload_drops_the_values() {
    let mut p = project();
    build(&mut p.db);
    p.db.with_lifecycle_tx(|tx| wipe_project_derived_data_in_conn(tx.conn()))
        .expect("wipe");
    assert_eq!(status(&mut p.db), FieldsStatus::Missing);
    assert_eq!(count(&mut p.db, "field_values"), 0);
}
