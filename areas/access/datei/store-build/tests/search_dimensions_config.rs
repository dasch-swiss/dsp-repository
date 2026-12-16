//! Search dimensions and groupings as configuration: storage, validation,
//! the configuration document, and their independence from the index.

use datei_store_build::ir::config_doc::{self, DroppedArtefact};
use datei_store_build::ir::search_dimensions::Dimension;
use datei_store_build::ir::search_index::{self, IndexStatus};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;

const PROJECT_ID: &str = "demo";

const TEI: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="w2"><teiHeader/><text><body>
    <div type="book" ana="GENESIS"><p>Wort</p></div><note xml:id="x"/><lb xml:id="x"/></body></text></TEI>"#;

const WITNESS: &str = r#"{"id":"witness","name":"Witness","element":"TEI","label":{"attribute":"xml:id"},
    "display_labels":[{"value":"w2","label":"Second"}],"filter":true}"#;
const BOOK: &str = r#"{"id":"book","name":"Book","element":"div","attr":{"name":"type","equals":"book"},
    "label":{"attribute":"ana"},"filter":false}"#;

struct Project {
    _dir: TempDir,
    db: IrDb,
    view: ViewId,
    /// The view's name as stored, the slug the errors and the document use.
    view_name: String,
}

/// One view `reading` over a file with a `TEI/@xml:id` and a `div[@type]`.
fn project() -> Project {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("Reading").expect("view");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, TEI, &ConflictMap::default()).expect("load");
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    db.rebuild_route_map(view).expect("route map");
    let view_name = db
        .with_lifecycle_tx(|tx| {
            Ok(tx
                .conn()
                .query_row("SELECT name FROM views WHERE id = ?1", [view.0], |r| r.get::<_, String>(0))?)
        })
        .expect("view name");
    Project { _dir: dir, db, view, view_name }
}

fn dimensions(json: &[&str]) -> Vec<Dimension> {
    json.iter().map(|j| serde_json::from_str(j).expect("dimension")).collect()
}

fn set_dimensions(db: &mut IrDb, list: &[Dimension]) -> Result<(), IrError> {
    db.with_lifecycle_tx(|tx| IrDb::set_search_dimensions_in_conn(tx.conn(), list))
}

fn get_dimensions(db: &mut IrDb) -> Result<Vec<Dimension>, IrError> {
    db.with_lifecycle_tx(|tx| IrDb::get_search_dimensions_in_conn(tx.conn()))
}

fn set_key(db: &mut IrDb, view: ViewId, key: &ViewConfigKey, json: &str) -> Result<(), IrError> {
    db.with_lifecycle_tx(|tx| view_config::set(tx, view, key, &json.to_string()))
}

fn export(db: &mut IrDb) -> config_doc::ConfigDoc {
    db.with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .expect("export")
}

fn apply(db: &mut IrDb, doc: &config_doc::ConfigDoc) -> Vec<DroppedArtefact> {
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, doc))
        .expect("apply")
        .dropped
}

fn invalid(result: Result<(), IrError>) -> String {
    match result {
        Err(IrError::InvalidConfig(m)) => m,
        other => panic!("expected InvalidConfig, got {other:?}"),
    }
}

#[test]
fn a_dimension_list_is_stored_in_order_and_absent_means_none() {
    let mut p = project();
    assert!(get_dimensions(&mut p.db).unwrap().is_empty());
    let list = dimensions(&[WITNESS, BOOK]);
    set_dimensions(&mut p.db, &list).unwrap();
    assert_eq!(get_dimensions(&mut p.db).unwrap(), list);
}

#[test]
fn a_refused_save_stores_nothing() {
    let mut p = project();
    let book =
        |id: &str| format!(r#"{{"id":"{id}","name":"A","element":"div","label":{{"attribute":"n"}},"filter":false}}"#);
    let m = invalid(set_dimensions(&mut p.db, &dimensions(&[&book("a"), &book("b")])));
    assert!(m.contains(r#"dimension "b": name "A" is used twice"#), "{m}");
    assert!(get_dimensions(&mut p.db).unwrap().is_empty(), "nothing stored");
}

#[test]
fn a_dimension_still_named_by_a_grouping_cannot_be_removed() {
    let mut p = project();
    set_dimensions(&mut p.db, &dimensions(&[WITNESS, BOOK])).unwrap();
    set_key(
        &mut p.db,
        p.view,
        &ViewConfigKey::SearchResultSets,
        r#"[{"id":"verses","name":"Verses","element":"p","grouping":"book"}]"#,
    )
    .unwrap();
    set_key(&mut p.db, p.view, &ViewConfigKey::SearchUnitListing, r#"{"grouping":"book"}"#).unwrap();

    // Removed, or renamed: either way no dimension "book" is left.
    let renamed = BOOK.replace(r#""id":"book""#, r#""id":"books""#);
    for list in [dimensions(&[WITNESS]), dimensions(&[WITNESS, &renamed])] {
        let m = invalid(set_dimensions(&mut p.db, &list));
        assert!(m.contains(r#"dimension "book""#), "{m}");
        assert!(m.contains(&format!(r#"listing "verses" of view {:?}"#, p.view_name)), "{m}");
        assert!(m.contains(&format!(r#"the unit listing of view {:?}"#, p.view_name)), "{m}");
        assert_eq!(
            get_dimensions(&mut p.db).unwrap(),
            dimensions(&[WITNESS, BOOK]),
            "nothing stored"
        );
    }
    // The unused dimension may go.
    set_dimensions(&mut p.db, &dimensions(&[BOOK])).unwrap();
    assert_eq!(get_dimensions(&mut p.db).unwrap(), dimensions(&[BOOK]));
}

#[test]
fn a_dimension_that_does_not_parse_is_refused_at_construction() {
    // (dimension, fragment)
    let cases = [
        (
            r#"{"id":"Bad","name":"A","element":"p","label":{"attribute":"n"},"filter":true}"#,
            "[a-z0-9-]+",
        ),
        (
            r#"{"id":"view","name":"A","element":"p","label":{"attribute":"n"},"filter":true}"#,
            "reserved",
        ),
        (
            r#"{"id":"a","name":"A","element":"p q","label":{"attribute":"n"},"filter":true}"#,
            "invalid element name",
        ),
        (
            r#"{"id":"a","name":"A","element":"p","label":{"attribute":"n"},"filter":true,"x":1}"#,
            "unknown field",
        ),
        (r#"{"id":"a","name":"A","element":"p"}"#, "filter"),
    ];
    for (json, fragment) in cases {
        let e = serde_json::from_str::<Dimension>(json).unwrap_err().to_string();
        assert!(e.contains(fragment), "{json}: {e}");
    }
}

#[test]
fn a_stored_list_that_fails_to_parse_is_an_error_not_an_empty_list() {
    let mut p = project();
    p.db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "INSERT INTO project_meta(key, value) VALUES('search_dimensions_json', 'not json')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(get_dimensions(&mut p.db), Err(IrError::InvalidConfig(_))));
}

#[test]
fn a_grouping_must_name_a_dimension_when_the_view_is_saved() {
    let mut p = project();
    set_dimensions(&mut p.db, &dimensions(&[WITNESS])).unwrap();
    let sets = |grouping: &str| format!(r#"[{{"id":"verses","name":"Verses","element":"p","grouping":"{grouping}"}}]"#);
    let unit = |grouping: &str| format!(r#"{{"grouping":"{grouping}"}}"#);

    set_key(&mut p.db, p.view, &ViewConfigKey::SearchResultSets, &sets("witness")).unwrap();
    set_key(&mut p.db, p.view, &ViewConfigKey::SearchUnitListing, &unit("witness")).unwrap();

    for (key, json) in [
        (ViewConfigKey::SearchResultSets, sets("book")),
        (ViewConfigKey::SearchUnitListing, unit("book")),
    ] {
        let m = invalid(set_key(&mut p.db, p.view, &key, &json));
        assert!(m.contains(&format!("view {:?}", p.view_name)), "{m}");
        assert!(m.contains(r#"grouping "book" is not a dimension of the project"#), "{m}");
    }
    let m = invalid(set_key(
        &mut p.db,
        p.view,
        &ViewConfigKey::SearchUnitListing,
        r#"{"colour":"red"}"#,
    ));
    assert!(m.contains("unknown field `colour`"), "{m}");

    p.db.with_lifecycle_tx(|tx| {
        let listing = view_config::resolve_search_unit_listing(tx.conn(), p.view)?;
        assert_eq!(listing.grouping.as_ref().map(|g| g.as_str()), Some("witness"));
        let sets = view_config::resolve_search_result_sets(tx.conn(), p.view)?;
        assert_eq!(sets[0].grouping.as_ref().map(|g| g.as_str()), Some("witness"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn dimensions_and_groupings_round_trip_through_the_document() {
    let mut p = project();
    let list = dimensions(&[WITNESS, BOOK]);
    set_dimensions(&mut p.db, &list).unwrap();
    set_key(
        &mut p.db,
        p.view,
        &ViewConfigKey::SearchResultSets,
        r#"[{"id":"verses","name":"Verses","element":"p","grouping":"book"}]"#,
    )
    .unwrap();
    set_key(
        &mut p.db,
        p.view,
        &ViewConfigKey::SearchUnitListing,
        r#"{"grouping":"witness"}"#,
    )
    .unwrap();

    let exported = export(&mut p.db);
    assert_eq!(exported.project.search_dimensions, list);
    // Through the TOML text the CLI reads and writes.
    let text = toml::to_string(&exported).expect("toml");
    let doc: config_doc::ConfigDoc = toml::from_str(&text).expect("parse");
    assert_eq!(doc, exported);

    let dropped = apply(&mut p.db, &doc);
    assert!(dropped.is_empty(), "{dropped:?}");
    assert_eq!(get_dimensions(&mut p.db).unwrap(), list);
    p.db.with_lifecycle_tx(|tx| {
        let view = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), &p.view_name)?.unwrap();
        let sets = view_config::resolve_search_result_sets(tx.conn(), view)?;
        assert_eq!(sets[0].grouping.as_ref().map(|g| g.as_str()), Some("book"));
        let listing = view_config::resolve_search_unit_listing(tx.conn(), view)?;
        assert_eq!(listing.grouping.as_ref().map(|g| g.as_str()), Some("witness"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_document_without_dimensions_leaves_none() {
    let mut p = project();
    set_dimensions(&mut p.db, &dimensions(&[WITNESS])).unwrap();
    let mut doc = export(&mut p.db);
    doc.project.search_dimensions.clear();
    assert!(!toml::to_string(&doc).unwrap().contains("search_dimensions"));
    assert!(apply(&mut p.db, &doc).is_empty());
    assert!(get_dimensions(&mut p.db).unwrap().is_empty());
}

#[test]
fn apply_drops_and_reports_what_the_project_cannot_hold() {
    let mut p = project();
    let mut doc = export(&mut p.db);
    doc.project.search_dimensions = dimensions(&[
        WITNESS,
        r#"{"id":"gone","name":"Gone","element":"nosuch","label":{"attribute":"n"},"filter":true}"#,
        r#"{"id":"no-attr","name":"No attr","element":"div","attr":{"name":"nosuch"},"label":{"attribute":"n"},"filter":true}"#,
        r#"{"id":"id-attr","name":"Id attr","element":"TEI","attr":{"name":"xml:id"},"label":{"attribute":"n"},"filter":true}"#,
    ]);
    doc.views[0].config.push(config_doc::ConfigEntryDoc {
        key: "search.result_sets".into(),
        value: r#"[{"id":"a","name":"A","element":"p","grouping":"gone"},
                   {"id":"b","name":"B","element":"p","grouping":"witness"},
                   {"id":"c","name":"C","element":"p"}]"#
            .into(),
    });
    doc.views[0].config.push(config_doc::ConfigEntryDoc {
        key: "search.unit_listing".into(),
        value: r#"{"grouping":"no-attr"}"#.into(),
    });

    let dropped = apply(&mut p.db, &doc);
    assert_eq!(
        dropped,
        vec![
            DroppedArtefact::Dimension { id: "gone".into(), element: "nosuch".into(), attribute: None },
            DroppedArtefact::Dimension {
                id: "no-attr".into(),
                element: "div".into(),
                attribute: Some("nosuch".into()),
            },
            DroppedArtefact::Grouping {
                view: p.view_name.clone(),
                listing: Some("a".into()),
                dimension: "gone".into(),
            },
            DroppedArtefact::Grouping {
                view: p.view_name.clone(),
                listing: None,
                dimension: "no-attr".into(),
            },
        ]
    );
    let kept: Vec<String> = get_dimensions(&mut p.db)
        .unwrap()
        .iter()
        .map(|d| d.id.as_str().to_string())
        .collect();
    assert_eq!(kept, ["witness", "id-attr"]);
    p.db.with_lifecycle_tx(|tx| {
        let view = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), &p.view_name)?.unwrap();
        let sets = view_config::resolve_search_result_sets(tx.conn(), view)?;
        let groupings: Vec<Option<&str>> = sets.iter().map(|s| s.grouping.as_ref().map(|g| g.as_str())).collect();
        assert_eq!(groupings, [None, Some("witness"), None]);
        assert_eq!(view_config::resolve_search_unit_listing(tx.conn(), view)?.grouping, None);
        Ok(())
    })
    .unwrap();
}

#[test]
fn apply_keeps_a_dimension_only_when_its_condition_can_match() {
    let mut p = project();
    let dim = |id: &str, rest: &str| {
        format!(r#"{{"id":"{id}","name":"{id}","label":{{"attribute":"n"}},"filter":false,{rest}}}"#)
    };
    // (id, condition, kept); grouping-only, so their number is free.
    let cases = [
        ("eq-hit", r#""element":"div","attr":{"name":"type","equals":"book"}"#, true),
        ("eq-miss", r#""element":"div","attr":{"name":"type","equals":"chapter"}"#, false),
        ("below-hit", r#""element":"p","ancestor":"div""#, true),
        ("below-miss", r#""element":"p","ancestor":"front""#, false),
        ("not-below", r#""element":"div","ancestor":"p""#, false),
        ("id-hit", r#""element":"TEI","attr":{"name":"xml:id","equals":"w2"}"#, true),
        ("id-miss", r#""element":"TEI","attr":{"name":"xml:id","equals":"w3"}"#, false),
        // A collided id reads as its source value, never as the stored form.
        (
            "collided-source",
            r#""element":"lb","attr":{"name":"xml:id","equals":"x"}"#,
            true,
        ),
        (
            "collided-stored",
            r#""element":"lb","attr":{"name":"xml:id","equals":"x__dup2"}"#,
            false,
        ),
    ];
    let mut doc = export(&mut p.db);
    let json: Vec<String> = cases.iter().map(|(id, rest, _)| dim(id, rest)).collect();
    doc.project.search_dimensions = dimensions(&json.iter().map(String::as_str).collect::<Vec<_>>());

    let dropped: Vec<String> = apply(&mut p.db, &doc)
        .into_iter()
        .map(|a| match a {
            DroppedArtefact::Dimension { id, .. } => id,
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    let expected = |kept: bool| -> Vec<&str> { cases.iter().filter(|c| c.2 == kept).map(|c| c.0).collect() };
    assert_eq!(dropped, expected(false));
    let stored = get_dimensions(&mut p.db).unwrap();
    let stored: Vec<&str> = stored.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(stored, expected(true));
}

#[test]
fn a_document_with_a_malformed_grouping_is_refused_before_anything_changes() {
    let mut p = project();
    let mut doc = export(&mut p.db);
    let mut entry = |key: &str, value: &str| {
        doc.views[0].config = vec![config_doc::ConfigEntryDoc { key: key.into(), value: value.into() }];
        config_doc::validate_definitions(&doc)
    };
    // A grouping naming no dimension is dropped on apply, not refused.
    entry("search.unit_listing", r#"{"grouping":"nosuch"}"#).unwrap();
    entry(
        "search.result_sets",
        r#"[{"id":"a","name":"A","element":"p","grouping":"nosuch"}]"#,
    )
    .unwrap();
    for (key, value, fragment) in [
        ("search.unit_listing", r#"{"grouping":"Bad Id"}"#, "[a-z0-9-]+"),
        ("search.unit_listing", r#"{"grouping":"view"}"#, "reserved"),
        ("search.unit_listing", "not json", "search.unit_listing"),
        (
            "search.result_sets",
            r#"[{"id":"a","name":"A","element":"p","grouping":"VIEW"}]"#,
            "[a-z0-9-]+",
        ),
        ("search.result_sets", r#"{"id":"a"}"#, "not a valid list"),
    ] {
        let Err(IrError::InvalidConfig(m)) = entry(key, value) else {
            panic!("{key} {value} must be refused");
        };
        assert!(m.contains(fragment), "{key} {value}: {m}");
    }
}

#[test]
fn a_document_with_an_invalid_dimension_list_aborts_the_apply() {
    let mut p = project();
    let before = export(&mut p.db);
    let mut doc = before.clone();
    doc.project.search_dimensions = dimensions(&[WITNESS, WITNESS]);
    let err =
        p.db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
            .expect_err("must abort");
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    assert_eq!(export(&mut p.db), before);
}

#[test]
fn changing_dimensions_or_groupings_leaves_the_index_current() {
    let mut p = project();
    search_index::build(&mut p.db, |_| {}).expect("build");
    let status = |db: &mut IrDb| db.with_lifecycle_tx(|tx| search_index::status(tx.conn())).expect("status");
    assert!(matches!(status(&mut p.db), IndexStatus::Current(_)));

    set_dimensions(&mut p.db, &dimensions(&[WITNESS, BOOK])).unwrap();
    assert!(matches!(status(&mut p.db), IndexStatus::Current(_)));
    set_key(
        &mut p.db,
        p.view,
        &ViewConfigKey::SearchResultSets,
        r#"[{"id":"verses","name":"Verses","element":"p","grouping":"book"}]"#,
    )
    .unwrap();
    set_key(
        &mut p.db,
        p.view,
        &ViewConfigKey::SearchUnitListing,
        r#"{"grouping":"witness"}"#,
    )
    .unwrap();
    assert!(matches!(status(&mut p.db), IndexStatus::Current(_)));
    set_dimensions(&mut p.db, &dimensions(&[BOOK, WITNESS])).unwrap();
    assert!(matches!(status(&mut p.db), IndexStatus::Current(_)));
}

#[test]
fn a_view_scoped_search_offers_only_filter_dimensions_once_each() {
    let mut p = project();
    set_dimensions(&mut p.db, &dimensions(&[WITNESS, BOOK])).unwrap();
    let key = ViewConfigKey::SearchScopedFilters;
    set_key(&mut p.db, p.view, &key, r#"["witness"]"#).unwrap();
    for (json, fragment) in [
        (r#"["book"]"#, r#""book" is not a filter dimension of the project"#),
        (r#"["nosuch"]"#, r#""nosuch" is not a filter dimension of the project"#),
        (r#"["witness","witness"]"#, r#""witness" is named twice"#),
        (r#"["Bad Id"]"#, "[a-z0-9-]+"),
        (r#""witness""#, "invalid type"),
    ] {
        let m = invalid(set_key(&mut p.db, p.view, &key, json));
        assert!(m.contains(&format!("view {:?}: search.scoped_filters", p.view_name)), "{m}");
        assert!(m.contains(fragment), "{json}: {m}");
    }
    p.db.with_lifecycle_tx(|tx| {
        let offered = view_config::resolve_search_scoped_filters(tx.conn(), p.view)?;
        assert_eq!(offered.iter().map(|d| d.as_str()).collect::<Vec<_>>(), ["witness"]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_dimension_a_view_scoped_search_offers_stays_a_filter() {
    let mut p = project();
    set_dimensions(&mut p.db, &dimensions(&[WITNESS, BOOK])).unwrap();
    set_key(&mut p.db, p.view, &ViewConfigKey::SearchScopedFilters, r#"["witness"]"#).unwrap();
    let grouping_only = WITNESS.replace(r#""filter":true"#, r#""filter":false"#);
    for list in [dimensions(&[BOOK]), dimensions(&[&grouping_only, BOOK])] {
        let m = invalid(set_dimensions(&mut p.db, &list));
        assert!(
            m.contains(&format!(
                r#"dimension "witness" must stay a filter: the view-scoped search of view {:?} offers it"#,
                p.view_name
            )),
            "{m}"
        );
        assert_eq!(
            get_dimensions(&mut p.db).unwrap(),
            dimensions(&[WITNESS, BOOK]),
            "nothing stored"
        );
    }
}

#[test]
fn apply_drops_a_scoped_filter_that_names_no_filter_dimension() {
    let mut p = project();
    let mut doc = export(&mut p.db);
    doc.project.search_dimensions = dimensions(&[WITNESS, BOOK]);
    doc.views[0].config.push(config_doc::ConfigEntryDoc {
        key: "search.scoped_filters".into(),
        value: r#"["book","witness","gone"]"#.into(),
    });
    let dropped = apply(&mut p.db, &doc);
    assert_eq!(
        dropped,
        [
            DroppedArtefact::ScopedFilter { view: p.view_name.clone(), dimension: "book".into() },
            DroppedArtefact::ScopedFilter { view: p.view_name.clone(), dimension: "gone".into() },
        ]
    );
    p.db.with_lifecycle_tx(|tx| {
        let view = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), &p.view_name)?.unwrap();
        let offered = view_config::resolve_search_scoped_filters(tx.conn(), view)?;
        assert_eq!(offered.iter().map(|d| d.as_str()).collect::<Vec<_>>(), ["witness"]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_document_with_a_malformed_scoped_filter_list_is_refused() {
    let mut p = project();
    let mut doc = export(&mut p.db);
    let mut entry = |value: &str| {
        doc.views[0].config =
            vec![config_doc::ConfigEntryDoc { key: "search.scoped_filters".into(), value: value.into() }];
        config_doc::validate_definitions(&doc)
    };
    // A filter naming no dimension is dropped on apply, not refused.
    entry(r#"["nosuch"]"#).unwrap();
    for (value, fragment) in [
        (r#"["Bad Id"]"#, "[a-z0-9-]+"),
        (r#"["a","a"]"#, "named twice"),
        ("not json", "search.scoped_filters"),
    ] {
        let Err(IrError::InvalidConfig(m)) = entry(value) else {
            panic!("{value} must be refused");
        };
        assert!(m.contains(fragment), "{value}: {m}");
    }
}

#[test]
fn a_view_scoped_search_round_trips_through_the_document() {
    let mut p = project();
    set_dimensions(&mut p.db, &dimensions(&[WITNESS, BOOK])).unwrap();
    set_key(&mut p.db, p.view, &ViewConfigKey::SearchScopedFilters, r#"["witness"]"#).unwrap();
    p.db.with_lifecycle_tx(|tx| {
        view_config::set(tx, p.view, &ViewConfigKey::SearchScopedLabel, &"Search the reading".to_string())
    })
    .unwrap();
    let doc = export(&mut p.db);
    assert!(apply(&mut p.db, &doc).is_empty());
    p.db.with_lifecycle_tx(|tx| {
        let view = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), &p.view_name)?.unwrap();
        assert_eq!(
            view_config::resolve_search_scoped_label(tx.conn(), view)?.as_deref(),
            Some("Search the reading")
        );
        let offered = view_config::resolve_search_scoped_filters(tx.conn(), view)?;
        assert_eq!(offered.iter().map(|d| d.as_str()).collect::<Vec<_>>(), ["witness"]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_scoped_filter_without_a_value_in_its_view_is_reported() {
    let mut p = project();
    let lang = r#"{"id":"lang","name":"Language","element":"foreign","label":{"attribute":"n"},"filter":true}"#;
    set_dimensions(&mut p.db, &dimensions(&[WITNESS, lang])).unwrap();
    set_key(&mut p.db, p.view, &ViewConfigKey::SearchScopedFilters, r#"["lang","witness"]"#).unwrap();
    p.db.with_lifecycle_tx(|tx| {
        view_config::set(tx, p.view, &ViewConfigKey::SearchScopedLabel, &"Search the reading".to_string())
    })
    .unwrap();
    let without =
        p.db.with_lifecycle_tx(|tx| datei_store_build::ir::search_query::scoped_filters_without_values(tx.conn()))
            .unwrap();
    assert_eq!(
        without,
        [datei_store_build::ir::search_query::ScopedFilterWithoutValue {
            view: p.view_name.clone(),
            dimension: "lang".into(),
        }]
    );
}
