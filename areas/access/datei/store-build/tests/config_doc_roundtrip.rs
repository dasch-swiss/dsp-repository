//! Configuration TOML export/apply.
//!
//! Covers:
//! - a full export → wipe → apply round-trip reproduces the whole configuration state (verified by
//!   re-exporting and comparing the two `ConfigDoc`s — views, view_config, split rules, file
//!   bindings, edited styles, page setup, and project_meta);
//! - the version / project-id gate refuses an incompatible document before touching any state;
//! - an unresolved `original_path` fails loudly and rolls back.
//!
//! Does NOT assert rendered output; the derived recompute is tested elsewhere.
//!
//! Uses a bare `rusqlite::Connection` in one test to read config back
//! independently of `export_config` (so a dropped field surfaces).

use datei_store_build::files::LogicalPath;
use datei_store_build::ir::config_doc::{
    self, ConfigDoc, ConfigEntryDoc, FileBindingDoc, ItemDoc, SplitEntryDoc, TocDoc,
};
use datei_store_build::ir::toc::TocRole;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{ContentModel, IrDb, IrError, PointerConfig, Position, SpacingOverride, WhitespaceConfig};
use tempfile::TempDir;

const PROJECT_ID: &str = "demo-project";

/// Export via a lifecycle tx (the established test pattern for calling a
/// read-only `&Connection` ir helper — `IrDb::conn` is crate-private).
fn export(db: &mut IrDb) -> ConfigDoc {
    db.with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .expect("export")
}

/// Seed a project with a non-trivial configuration and return the
/// `original_path` of the one registered TEI source file.
fn seed_config(db: &mut IrDb) -> String {
    let tei_path = "texts/main.xml".to_string();
    db.with_lifecycle_tx(|tx| {
        // Project-level config.
        datei_store_build::ir::db::set_pointer_config_in_conn(
            tx.conn(),
            &PointerConfig::PositiveList {
                attributes: vec!["target".into(), "ref".into()],
                elements: None,
            },
        )?;
        datei_store_build::ir::db::set_whitespace_config_in_conn(
            tx.conn(),
            &WhitespaceConfig {
                honour_xml_space: false,
                content_model: [("bibl".to_string(), ContentModel::ElementOnly)].into(),
                overrides: vec![SpacingOverride {
                    selector: "tei-w".into(),
                    at: Some(Position::Before),
                    space: Some(false),
                    pattern: Some("^[.,;:!]$".into()),
                    move_edges_out: false,
                }],
            },
        )?;
        IrDb::set_adopted_fonts_in_conn(tx.conn(), &["Junicode".to_string()])?;
        IrDb::set_publisher_levels_enabled_in_conn(tx.conn(), false)?;

        // One loaded source file.
        let sfid = datei_store_build::ir::db::register_source_file_in_conn(
            tx.conn(),
            &datei_store_build::files::LogicalPath::new(&tei_path).unwrap(),
            &tei_path,
            ViewFileKind::Tei,
        )?;

        // A view with a slug + label.
        let view_id = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "reading", "Reading View")?;

        // view_config: a plain scalar + the four split-config fields.
        use datei_store_build::ir::view_config::{self, ViewConfigKey};
        view_config::set(tx, view_id, &ViewConfigKey::CssBaseStylesheet, &"extracted".to_string())?;
        view_config::set(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigMode { source_file_id: sfid },
            &"per_element".to_string(),
        )?;
        view_config::set(
            tx,
            view_id,
            &ViewConfigKey::SplitConfigSplitElement { source_file_id: sfid },
            &"pb".to_string(),
        )?;

        // File binding.
        datei_store_build::ir::view_files::bind_file(tx, view_id, sfid, ViewFileKind::Tei, 0)?;

        // A second view sharing the same source file, to exercise
        // multi-view export/apply and the ORDER BY id + fresh-id path.
        let view2 = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "apparatus", "Apparatus View")?;
        view_config::set(
            tx,
            view2,
            &ViewConfigKey::SplitConfigSplitPath { source_file_id: sfid },
            &r#"[{"name":"body","attributes":[]},{"name":"div","attributes":[]}]"#.to_string(),
        )?;
        datei_store_build::ir::view_files::bind_file(tx, view2, sfid, ViewFileKind::Tei, 0)?;
        // Every view carries a page setup — the invariant view creation
        // establishes. Without it this view would export
        // `page_setup: None` and re-import as the seeded default, so the
        // round-trip identity assertion below would compare unequal for a
        // reason that has nothing to do with faithful serialisation.
        datei_store_build::ir::page_setup::seed_default(tx.conn(), view2)?;

        // Edited styles: two rows on the same element to exercise order.
        datei_store_build::ir::view_edited_styles::insert(
            tx.conn(),
            view_id,
            "hi",
            "tei-hi",
            0,
            "font-weight: bold;",
            None,
        )?;
        datei_store_build::ir::view_edited_styles::insert(
            tx.conn(),
            view_id,
            "hi",
            "tei-hi[data-rend=italic]",
            1,
            "font-style: italic;",
            None,
        )?;

        // Page setup: a grid with one slot and two items with a
        // deliberately non-even column split, one item bound to the slot.
        use datei_store_build::ir::page_setup::{self, SlotFlags};
        page_setup::ensure_grid(tx.conn(), view_id)?;
        let slot_id = page_setup::create_slot(
            tx.conn(),
            view_id,
            "facsimile",
            datei_store_build::ir::SlotKind::Text,
            SlotFlags {
                ignore_chunk_boundaries: true,
                dom_equivalent: false,
                keep_only_targets_of_chunk_refs: false,
                keep_only_sources_linking_to_chunk: false,
                unreached_entries: datei_store_build::ir::UnreachedEntries::Hide,
            },
            "tei-pb",
            Some(r#"["facs"]"#),
        )?;
        // Row 0: two items, spans 4 / 8 (non-even).
        insert_item(tx.conn(), view_id, 0, 0, 4, Some(slot_id.0));
        insert_item(tx.conn(), view_id, 0, 4, 8, None);
        // Row 1: one full-width item.
        insert_item(tx.conn(), view_id, 1, 0, 12, None);

        // A DaTEI Table definition (rows, cells, a file-restricted
        // scope) plus a table-kind slot bound to it, so the round-trip
        // exercises `[[views.tables]]` and the slot kind/table fields.
        use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
        let table_id = dt_tables::create_table(tx.conn(), view_id, "verses")?;
        dt_tables::save_definition(
            tx.conn(),
            table_id,
            &DtTableDef {
                name: "verses".into(),
                containment_path: Some("TEI > text > body".into()),
                file_ids_json: datei_store_build::ir::dt_file_selection::DtFileSelection::Ids(vec![sfid]).to_json(),
                restrict_to_current_chunk: true,
                condition: "true".into(),
                style_json: None,
                rows: vec![DtRowDef {
                    name: "verse".into(),
                    picker_element: "l".into(),
                    filter_json: Some(r#"[{"attr":"n","op":"present"}]"#.into()),
                    condition: r#"matches(node.id, "\\.30$")"#.into(),
                    style_json: None,
                    level: None,
                    cells: vec![DtCellDef {
                        condition: "true".into(),
                        value_json: Some(r#"[{"type":"node"}]"#.into()),
                        style_json: None,
                    }],
                }],
            },
        )?;
        let table_slot = page_setup::create_slot(
            tx.conn(),
            view_id,
            "painted",
            datei_store_build::ir::SlotKind::Table,
            SlotFlags::default(),
            "text",
            None,
        )?;
        page_setup::set_slot_kind(tx.conn(), table_slot, datei_store_build::ir::SlotKind::Table, Some(table_id))?;
        Ok(())
    })
    .expect("seed config");
    tei_path
}

/// Raw grid-item insert for seeding (mirrors the production apply path,
/// which also writes exact spans directly).
fn insert_item(
    conn: &rusqlite::Connection,
    view_id: datei_store_build::ir::ViewId,
    row: u32,
    col_start: u32,
    col_span: u32,
    slot_id: Option<i64>,
) {
    conn.execute(
        "INSERT INTO page_setup_grid_items (view_id, row_index, col_start, col_span, slot_id) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![view_id.0, row, col_start, col_span, slot_id],
    )
    .expect("insert grid item");
}

#[test]
fn chunking_and_container_round_trip_through_export_and_apply() {
    // Both ride the generic `view.config` path — no per-key export or
    // apply code. This asserts that, since the chunking is fixed at
    // creation and a restored view must come back with the same one.
    use datei_store_build::ir::types::{SlotPickerAttribute, SlotPickerAttributeOp};
    use datei_store_build::ir::view_config::{self, Chunking, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let filter = vec![SlotPickerAttribute {
        attr: "type".into(),
        op: SlotPickerAttributeOp::Eq,
        value: Some("chapter".into()),
    }];
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            view_config::set(tx, vid, &ViewConfigKey::ViewChunking, &"container".to_string())?;
            view_config::set(tx, vid, &ViewConfigKey::ContainerElement, &"div".to_string())?;
            view_config::set(
                tx,
                vid,
                &ViewConfigKey::ContainerFilterJson,
                &serde_json::to_string(&filter).unwrap(),
            )?;
            Ok(vid)
        })
        .expect("write chunking");

    let exported = export(&mut db);
    let config = &exported.views[0].config;
    assert!(
        config.iter().any(|e| e.key == "view.chunking" && e.value == "container"),
        "the chunking is exported through the generic config section"
    );
    assert!(
        config.iter().any(|e| e.key == "container.element" && e.value == "div"),
        "and so is the container definition"
    );

    // Wipe and re-apply, then read it back through the one accessor.
    db.with_lifecycle_tx(|tx| datei_store_build::ir::config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    let back = db
        .with_lifecycle_tx(|tx| view_config::resolve_chunking(tx.conn(), view_id))
        .expect("resolve");
    assert_eq!(
        back,
        Chunking::Container(Some(datei_store_build::ir::container::ContainerDef {
            element: "div".into(),
            filter,
        }))
    );
}

#[test]
fn column_control_label_and_css_round_trip_and_blank_reads_as_absent() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let css = ".col-control {\n  color: red;\n}\n";
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            assert_eq!(view_config::resolve_column_control_label(tx.conn(), vid)?, None);
            assert_eq!(view_config::resolve_column_control_css(tx.conn(), vid)?, None);
            // Whitespace-only label reads as absent.
            view_config::set(tx, vid, &ViewConfigKey::ViewColumnControlLabel, &"  \n".to_string())?;
            assert_eq!(view_config::resolve_column_control_label(tx.conn(), vid)?, None);
            view_config::set(tx, vid, &ViewConfigKey::ViewColumnControlLabel, &" Spalten ".to_string())?;
            view_config::set(tx, vid, &ViewConfigKey::ViewColumnControlCss, &css.to_string())?;
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    // Cleared before applying, so only the exported document can bring the
    // rows back.
    db.with_lifecycle_tx(|tx| {
        view_config::delete(tx, view_id, &ViewConfigKey::ViewColumnControlLabel)?;
        view_config::delete(tx, view_id, &ViewConfigKey::ViewColumnControlCss)
    })
    .expect("clear");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    let (label, back_css) = db
        .with_lifecycle_tx(|tx| {
            Ok((
                view_config::resolve_column_control_label(tx.conn(), view_id)?,
                view_config::resolve_column_control_css(tx.conn(), view_id)?,
            ))
        })
        .expect("resolve");
    assert_eq!(label.as_deref(), Some(" Spalten "));
    assert_eq!(back_css.as_deref(), Some(css));
}

#[test]
fn popover_slots_round_trip_and_a_non_list_is_refused() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            assert!(view_config::resolve_popover_slots(tx.conn(), vid)?.is_empty());
            assert!(
                view_config::set(tx, vid, &ViewConfigKey::ViewPopoverSlots, &r#"{"brief":1}"#.to_string()).is_err()
            );
            view_config::set(tx, vid, &ViewConfigKey::ViewPopoverSlots, &r#"["brief"]"#.to_string())?;
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &ViewConfigKey::ViewPopoverSlots))
        .expect("clear");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    let slots = db
        .with_lifecycle_tx(|tx| view_config::resolve_popover_slots(tx.conn(), view_id))
        .expect("resolve");
    assert_eq!(slots, ["brief"]);
}

const VALID_TOGGLES: &str = r#"[
  {"name":"normalised","label":"Normalised spelling","options":[{"name":"on","label":"On"}]},
  {"name":"script","label":"Script","options":[{"name":"Latin","label":"Latin"},{"name":"Greek","label":"Greek"}],"default":"Latin"}
]"#;

/// Each invalid `view.toggles` value with the toggle its error must name.
const INVALID_TOGGLES: &[(&str, &str)] = &[
    (
        r#"[{"name":"Bad Name","label":"L","options":[{"name":"a","label":"A"}]}]"#,
        "Bad Name",
    ),
    (r#"[{"name":"t1","label":"L","options":[{"name":"a b","label":"A"}]}]"#, "t1"),
    (r#"[{"name":"t2","label":"  ","options":[{"name":"a","label":"A"}]}]"#, "t2"),
    (r#"[{"name":"t3","label":"L","options":[{"name":"a","label":" "}]}]"#, "t3"),
    (r#"[{"name":"t4","label":"L","options":[]}]"#, "t4"),
    (
        r#"[{"name":"t5","label":"L","options":[{"name":"a","label":"A"}]},
            {"name":"t5","label":"M","options":[{"name":"b","label":"B"}]}]"#,
        "t5",
    ),
    (
        r#"[{"name":"t6","label":"L","options":[{"name":"a","label":"A"},{"name":"a","label":"B"}],"default":"a"}]"#,
        "t6",
    ),
    (r#"[{"name":"t7","label":"L","options":[{"name":"off","label":"Off"}]}]"#, "t7"),
    (
        r#"[{"name":"t8","label":"L","options":[{"name":"a","label":"A"},{"name":"b","label":"B"}]}]"#,
        "t8",
    ),
    (
        r#"[{"name":"t9","label":"L","options":[{"name":"a","label":"A"},{"name":"b","label":"B"}],"default":"c"}]"#,
        "t9",
    ),
    (
        r#"[{"name":"t10","label":"L","options":[{"name":"a","label":"A"}],"default":"a"}]"#,
        "t10",
    ),
];

#[test]
fn view_toggles_round_trip_unchanged() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            assert!(view_config::resolve_toggles(tx.conn(), vid)?.is_empty());
            view_config::set(tx, vid, &ViewConfigKey::ViewToggles, &VALID_TOGGLES.to_string())?;
            Ok(vid)
        })
        .expect("write");
    let written = db
        .with_lifecycle_tx(|tx| view_config::resolve_toggles(tx.conn(), view_id))
        .expect("resolve");
    assert_eq!(written.len(), 2);
    assert_eq!(written[1].default.as_deref(), Some("Latin"));

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &ViewConfigKey::ViewToggles))
        .expect("clear");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    let restored = db
        .with_lifecycle_tx(|tx| view_config::resolve_toggles(tx.conn(), view_id))
        .expect("resolve");
    assert_eq!(restored, written);
    assert_eq!(export(&mut db), exported);
}

#[test]
fn invalid_view_toggles_are_refused_on_write_and_on_import() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let good = export(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading"))
        .expect("find")
        .expect("reading view exists");
    let view_name = good.views[0].name.clone();

    for (json, toggle) in INVALID_TOGGLES {
        let mut bad = good.clone();
        bad.views[0].config.push(ConfigEntryDoc {
            key: ViewConfigKey::ViewToggles.to_dotted(),
            value: (*json).to_string(),
        });
        let err = db
            .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
            .expect_err(json)
            .to_string();
        assert!(
            err.contains(&view_name) && err.contains(toggle),
            "import error must name the view and toggle {toggle:?}: {err}"
        );

        let err = db
            .with_lifecycle_tx(|tx| view_config::set(tx, view_id, &ViewConfigKey::ViewToggles, &(*json).to_string()))
            .expect_err(json)
            .to_string();
        assert!(
            err.contains(&view_name) && err.contains(toggle),
            "write error must name the view and toggle {toggle:?}: {err}"
        );
    }

    let stored = db
        .with_lifecycle_tx(|tx| view_config::resolve_toggles(tx.conn(), view_id))
        .expect("resolve");
    assert!(stored.is_empty());
}

const SPELLING: &str = r#"[{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}]"#;

fn toggle_binding(levels: &str) -> String {
    format!(
        r#"[{{"name":"spell","label":"Spelling","default":"orig","options":[
            {{"name":"orig","label":"Original"}},
            {{"name":"nrm","label":"Normalised","levels":{levels}}}]}}]"#
    )
}

fn declare_spelling(db: &mut IrDb) -> ConfigDoc {
    let mut doc = export(db);
    doc.project.realisation = serde_json::from_str(SPELLING).expect("realisation");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply declaration");
    doc
}

#[test]
fn test_realisation_bindings_valid_apply_and_round_trip() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    declare_spelling(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading"))
        .expect("find")
        .expect("reading view exists");
    db.with_lifecycle_tx(|tx| {
        view_config::set(
            tx,
            view_id,
            &ViewConfigKey::ViewToggles,
            &toggle_binding(r#"{"spelling":"norm"}"#),
        )?;
        view_config::set(
            tx,
            view_id,
            &ViewConfigKey::ViewRealisation,
            &r#"{"spelling":{"level":"all","substitute":true}}"#.to_string(),
        )
    })
    .expect("write");
    let settings = db
        .with_lifecycle_tx(|tx| view_config::resolve_view_realisations(tx.conn(), view_id))
        .expect("resolve");
    assert_eq!(settings.len(), 1);

    let exported = export(&mut db);
    let entry = |key: ViewConfigKey| -> serde_json::Value {
        let value = exported
            .views
            .iter()
            .flat_map(|v| &v.config)
            .find(|e| e.key == key.to_dotted())
            .unwrap_or_else(|| panic!("exported document lacks {}", key.to_dotted()))
            .value
            .clone();
        serde_json::from_str(&value).expect("json")
    };
    assert_eq!(
        entry(ViewConfigKey::ViewRealisation),
        serde_json::json!({"spelling": {"level": "all", "substitute": true}})
    );
    let toggles = entry(ViewConfigKey::ViewToggles);
    assert_eq!(toggles[0]["options"][1]["levels"], serde_json::json!({"spelling": "norm"}));

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("re-apply");
    assert_eq!(export(&mut db), exported);
}

#[test]
fn test_realisation_binding_unknown_level_refused_naming_view_toggle_and_binding() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let good = declare_spelling(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading"))
        .expect("find")
        .expect("reading view exists");
    let view_name = good.views[0].name.clone();

    for (levels, binding) in [
        (r#"{"spelling":"nrm"}"#, "spelling=nrm"),
        (r#"{"punctuation":"all"}"#, "punctuation=all"),
    ] {
        let json = toggle_binding(levels);
        let mut bad = good.clone();
        bad.views[0].config.push(ConfigEntryDoc {
            key: ViewConfigKey::ViewToggles.to_dotted(),
            value: json.clone(),
        });
        let err = db
            .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
            .expect_err(levels)
            .to_string();
        for part in [view_name.as_str(), "spell", binding] {
            assert!(err.contains(part), "import error must contain {part:?}: {err}");
        }
        let err = db
            .with_lifecycle_tx(|tx| view_config::set(tx, view_id, &ViewConfigKey::ViewToggles, &json))
            .expect_err(levels)
            .to_string();
        for part in [view_name.as_str(), "spell", binding] {
            assert!(err.contains(part), "write error must contain {part:?}: {err}");
        }
    }

    let json = r#"{"spelling":{"level":"nrm"}}"#.to_string();
    let err = db
        .with_lifecycle_tx(|tx| view_config::set(tx, view_id, &ViewConfigKey::ViewRealisation, &json))
        .expect_err("unknown level")
        .to_string();
    assert!(err.contains(&view_name) && err.contains("spelling=nrm"), "{err}");
    let mut bad = good.clone();
    bad.views[0]
        .config
        .push(ConfigEntryDoc { key: ViewConfigKey::ViewRealisation.to_dotted(), value: json });
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
        .expect_err("unknown level")
        .to_string();
    assert!(err.contains(&view_name) && err.contains("spelling=nrm"), "{err}");
}

#[test]
fn view_heading_round_trips_and_blank_reads_as_absent() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            assert_eq!(view_config::resolve_view_heading(tx.conn(), vid)?, None);
            view_config::set(tx, vid, &ViewConfigKey::ViewHeading, &"  \n".to_string())?;
            assert_eq!(view_config::resolve_view_heading(tx.conn(), vid)?, None);
            view_config::set(tx, vid, &ViewConfigKey::ViewHeading, &"Die Briefe".to_string())?;
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    // Cleared before applying, so only the exported document can bring the
    // row back.
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &ViewConfigKey::ViewHeading))
        .expect("clear");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    let heading = db
        .with_lifecycle_tx(|tx| view_config::resolve_view_heading(tx.conn(), view_id))
        .expect("resolve");
    assert_eq!(heading.as_deref(), Some("Die Briefe"));
}

#[test]
fn view_page_width_round_trips_and_an_unknown_value_reads_as_full() {
    use datei_store_build::ir::view_config::{self, PageWidth, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            assert_eq!(view_config::resolve_page_width(tx.conn(), vid)?, PageWidth::Full);
            view_config::set(tx, vid, &ViewConfigKey::ViewPageWidth, &"page".to_string())?;
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &ViewConfigKey::ViewPageWidth))
        .expect("clear");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    let read = |db: &mut IrDb| {
        db.with_lifecycle_tx(|tx| view_config::resolve_page_width(tx.conn(), view_id))
            .expect("resolve")
    };
    assert_eq!(read(&mut db), PageWidth::Page);

    db.with_lifecycle_tx(|tx| view_config::set(tx, view_id, &ViewConfigKey::ViewPageWidth, &"a4".to_string()))
        .expect("write unknown");
    assert_eq!(read(&mut db), PageWidth::Full);
}

#[test]
fn export_apply_round_trips_full_config() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    // Export the seeded config.
    let exported = export(&mut db);

    // Sanity: the export captured the non-trivial parts.
    let view = &exported.views[0];
    assert_eq!(view.name, "reading");
    assert_eq!(view.split.len(), 2, "two split fields exported");
    assert!(view.split.iter().all(|s| s.original_path == "texts/main.xml"));
    assert_eq!(view.edited_styles.len(), 2);
    let ps = view.page_setup.as_ref().expect("page setup exported");
    assert_eq!(ps.slots.len(), 2);
    assert_eq!(ps.items.len(), 3);
    assert_eq!(view.tables.len(), 1, "table definition exported");
    assert_eq!(
        view.tables[0].files,
        Some(datei_store_build::ir::config_doc::DtFilesDoc::Paths { paths: vec!["texts/main.xml".to_string()] }),
        "table file subset re-keyed on original_path"
    );
    let table_slot = ps.slots.iter().find(|s| s.name == "painted").expect("table slot exported");
    assert_eq!(
        ps.slots
            .iter()
            .find(|s| s.name == "facsimile")
            .expect("text slot exported")
            .unreached_entries,
        datei_store_build::ir::UnreachedEntries::Hide
    );
    assert_eq!(table_slot.kind, "table");
    assert_eq!(table_slot.dt_table.as_deref(), Some("verses"));
    assert!(
        ps.items.iter().any(|i| i.col_span == 4) && ps.items.iter().any(|i| i.col_span == 8),
        "non-even spans preserved in export"
    );

    // Apply the exported doc into the (still-seeded) DB — wipe-and-rebuild.
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");

    // Re-export and compare: a faithful round-trip yields an identical
    // document (views recreated with fresh ids, but everything keyed on
    // stable handles, so the document is byte-for-byte the same).
    let reexported = export(&mut db);
    assert_eq!(
        exported, reexported,
        "config round-trips exactly through export → apply → export"
    );

    db.close().unwrap();
}

#[test]
fn apply_config_marks_the_project_restored_without_leaking_into_the_toml() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    // A freshly-loaded project is not restored.
    assert!(!db.is_restored().unwrap(), "seeded project starts as loaded, not restored");

    let exported = export(&mut db);

    // Applying a configuration document flags it.
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    assert!(db.is_restored().unwrap(), "apply_config marks the project restored");

    // The provenance flag must not travel in the exported document, and a
    // second apply's wipe must preserve it.
    let reexported = export(&mut db);
    assert_eq!(exported, reexported, "provenance flag does not leak into the config document");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &reexported))
        .expect("re-apply");
    assert!(
        db.is_restored().unwrap(),
        "provenance survives the wipe-and-rebuild of a second apply"
    );

    db.close().unwrap();
}

#[test]
fn a_slot_name_that_breaks_the_name_rule_is_refused_by_the_gate() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    config_doc::validate_definitions(&doc).expect("exported names are valid");
    doc.views[0].page_setup.as_mut().unwrap().slots[0].name = "Bad Name\"".into();
    let err = config_doc::validate_definitions(&doc).unwrap_err();
    assert!(matches!(&err, IrError::InvalidConfig(m) if m.contains("slot name")), "{err:?}");
    db.close().unwrap();
}

#[test]
fn a_root_relative_url_in_an_edited_body_or_column_control_css_is_refused() {
    use datei_store_build::ir::config_doc::EditedStyleDoc;
    use datei_store_build::ir::view_config::ViewConfigKey;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let doc = export(&mut db);
    config_doc::validate_definitions(&doc).expect("exported document is valid");
    let view_name = doc.views[0].name.clone();

    let mut with_body = doc.clone();
    with_body.views[0].edited_styles.push(EditedStyleDoc {
        element: "hi".into(),
        selector: "tei-hi".into(),
        order_idx: 99,
        css_body: "background: url(/x.png)".into(),
        label_generator: None,
    });
    let err = config_doc::validate_definitions(&with_body).unwrap_err();
    assert!(
        matches!(&err, IrError::InvalidConfig(m)
            if m.contains(&view_name) && m.contains("tei-hi") && m.contains("url(/x.png)")),
        "{err:?}"
    );

    let mut with_control = doc.clone();
    with_control.views[0].config.push(ConfigEntryDoc {
        key: ViewConfigKey::ViewColumnControlCss.to_dotted(),
        value: ".a { background: url(//h/x.png) }".into(),
    });
    let err = config_doc::validate_definitions(&with_control).unwrap_err();
    assert!(
        matches!(&err, IrError::InvalidConfig(m)
            if m.contains(&view_name) && m.contains("url(//h/x.png)")),
        "{err:?}"
    );
    db.close().unwrap();
}

#[test]
fn an_imported_toggle_label_is_stored_trimmed() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    let items = &mut doc.views[0].page_setup.as_mut().unwrap().items;
    items[0].hideable = true;
    items[0].toggle_label = "  Notes ".into();
    items[1].hideable = true;
    items[1].toggle_label = "   ".into();
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    let reexported = export(&mut db);
    let items = &reexported.views[0].page_setup.as_ref().unwrap().items;
    assert_eq!(items[0].toggle_label, "Notes");
    assert_eq!(items[1].toggle_label, "");
    db.close().unwrap();
}

/// The seeded table with a second row added, so levels can differ.
fn doc_with_two_rows(db: &mut IrDb) -> ConfigDoc {
    let mut doc = export(db);
    let rows = &mut doc.views[0].tables[0].rows;
    let mut second = rows[0].clone();
    second.name = format!("{}-second", rows[0].name);
    rows.push(second);
    doc
}

#[test]
fn row_levels_round_trip_through_export_and_apply() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = doc_with_two_rows(&mut db);
    doc.views[0].tables[0].rows[0].level = Some(1);
    doc.views[0].tables[0].rows[1].level = Some(2);

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    let reexported = export(&mut db);
    assert_eq!(reexported, doc);
    let levels: Vec<_> = reexported.views[0].tables[0].rows.iter().map(|r| r.level).collect();
    assert_eq!(levels, vec![Some(1), Some(2)]);
    db.close().unwrap();
}

#[test]
fn a_document_with_mixed_row_levels_is_refused_before_writing() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);

    let mut bad = doc_with_two_rows(&mut db);
    bad.views[0].tables[0].rows[0].level = Some(1);

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
        .expect_err("every row needs a level when one row has one");
    assert_eq!(before, export(&mut db), "a refused apply must not mutate the project");
    db.close().unwrap();
}

#[test]
fn apply_refuses_version_mismatch_before_touching_state() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);

    // A document stamped with a bogus schema version.
    let mut bad = before.clone();
    bad.meta.schema_version = 999;

    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
        .expect_err("must refuse");
    assert!(
        matches!(err, IrError::ConfigVersionMismatch { .. }),
        "expected ConfigVersionMismatch, got {err:?}"
    );

    // State untouched.
    let after = export(&mut db);
    assert_eq!(before, after, "a refused apply must not mutate the project");
    db.close().unwrap();
}

#[test]
fn apply_refuses_project_id_mismatch() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);
    let doc = export(&mut db);

    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, "a-different-project", &doc))
        .expect_err("must refuse");
    assert!(
        matches!(err, IrError::ConfigProjectMismatch { .. }),
        "expected ConfigProjectMismatch, got {err:?}"
    );
    db.close().unwrap();
}

#[test]
fn apply_fails_loudly_on_unresolved_file_and_rolls_back() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);

    // A document that binds a file absent from the loaded state.
    let mut doc = before.clone();
    doc.views[0].files.push(FileBindingDoc {
        original_path: "texts/does-not-exist.xml".into(),
        kind: "tei".into(),
        sort_index: 9,
    });

    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("must fail on unresolved ref");
    assert!(
        matches!(err, IrError::UnresolvedConfigRef(_)),
        "expected UnresolvedConfigRef, got {err:?}"
    );

    // The whole apply is one transaction: the wipe rolled back too, so
    // the original config is intact.
    let after = export(&mut db);
    assert_eq!(before, after, "failed apply must roll back the wipe");
    db.close().unwrap();
}

#[test]
fn toml_serialisation_round_trips() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);
    let doc = export(&mut db);

    let toml_text = toml::to_string(&doc).expect("serialise");
    let parsed: ConfigDoc = toml::from_str(&toml_text).expect("deserialise");
    assert_eq!(doc, parsed, "ConfigDoc survives a TOML text round-trip");

    // The dotted plain-config key is present and readable in the text.
    assert!(toml_text.contains("css.base_stylesheet"), "plain config key present in TOML");
    let _ = ConfigEntryDoc { key: String::new(), value: String::new() };
    let _ = SplitEntryDoc {
        original_path: String::new(),
        field: String::new(),
        value: String::new(),
    };
    db.close().unwrap();
}

/// Independent verification: after apply, read the rebuilt config back
/// through raw SQL (NOT `export_config`), so a field missing from both
/// the DTO and the exporter — which the export==reexport check cannot
/// catch — would surface here.
#[test]
fn apply_persists_config_verified_by_raw_read() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);
    let doc = export(&mut db);

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");

    // Raw read-back through a bare connection, bypassing export_config.
    let conn = rusqlite::Connection::open(&db_path).expect("open raw");

    // The plain config key is actually persisted with its value.
    let base: String = conn
        .query_row(
            "SELECT vc.value FROM view_config vc \
             JOIN views v ON v.id = vc.view_id \
             WHERE v.name = 'reading' AND vc.key = 'css.base_stylesheet'",
            [],
            |r| r.get(0),
        )
        .expect("css.base_stylesheet row present after apply");
    assert_eq!(base, "extracted");

    // Both split-config rows are persisted (keyed by the rebuilt
    // source_file_id via a split_config.<id>.<field> key).
    let split_rows: i64 = conn
        .query_row(
            "SELECT COUNT(1) FROM view_config vc \
             JOIN views v ON v.id = vc.view_id \
             WHERE v.name = 'reading' AND vc.key LIKE 'split_config.%'",
            [],
            |r| r.get(0),
        )
        .expect("count split rows");
    assert_eq!(split_rows, 2, "both split-config rows persisted");

    // Page-setup items with their exact spans survive.
    let items: Vec<(i64, i64)> = {
        let mut stmt = conn
            .prepare(
                "SELECT col_start, col_span FROM page_setup_grid_items gi \
                 JOIN views v ON v.id = gi.view_id \
                 WHERE v.name = 'reading' ORDER BY row_index, col_start",
            )
            .unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        rows
    };
    assert_eq!(items, vec![(0, 4), (4, 8), (0, 12)], "exact spans persisted");

    conn.close().unwrap();
    db.close().unwrap();
}

/// A document carrying a malformed `view_config` key is rejected (fail
/// loud) rather than writing an unreadable row.
#[test]
fn apply_rejects_malformed_view_config_key() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);

    doc.views[0]
        .config
        .push(ConfigEntryDoc { key: "totally.bogus.key".into(), value: "x".into() });

    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("must reject a malformed key");
    assert!(
        matches!(err, IrError::UnresolvedConfigRef(_)),
        "expected UnresolvedConfigRef for a bad key, got {err:?}"
    );
    db.close().unwrap();
}

// ---------------------------------------------------------------------------
// Page-setup invariant: every view has a page setup, so the render path
// can rely on one. Restore upholds that for a document carrying no
// `[page_setup]` section (hand-written, or written before the section
// existed) by seeding the default.
// ---------------------------------------------------------------------------

#[test]
fn applying_a_doc_without_page_setup_still_yields_a_default_page_setup() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let mut doc = export(&mut db);
    assert!(
        doc.views.iter().any(|v| v.page_setup.is_some()),
        "the seeded fixture exports a page setup — otherwise this test proves nothing"
    );
    // Strip it, mimicking a document that predates the section.
    for view in &mut doc.views {
        view.page_setup = None;
    }

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");

    let views = db.list_views().expect("list views");
    assert!(!views.is_empty(), "restore recreated the views");
    for (view_id, _slug) in views {
        let (grid, items, slots) = db
            .with_lifecycle_tx(|tx| {
                use datei_store_build::ir::page_setup;
                Ok::<_, datei_store_build::ir::IrError>((
                    page_setup::get_grid(tx.conn(), view_id)?,
                    page_setup::list_grid_items(tx.conn(), view_id)?,
                    page_setup::list_slots(tx.conn(), view_id)?,
                ))
            })
            .expect("read page setup");
        assert!(grid.is_some(), "view {view_id:?} must have a grid after restore");
        assert_eq!(items.len(), 1, "view {view_id:?}: one default item");
        assert!(slots.is_empty(), "view {view_id:?}: no slots seeded");
        assert_eq!(items[0].slot_id, None, "view {view_id:?}: the default item is unbound");
    }

    db.close().unwrap();
}

/// The tri-state `files` field survives a TOML round-trip in all three
/// shapes — the configuration document's format
/// (`toml::to_string_pretty` / `toml::from_str`). Absent = None,
/// `{ all = true }` = All, `{ paths = [...] }` = a subset.
#[test]
fn dt_table_files_tri_state_round_trips_through_toml() {
    use datei_store_build::ir::config_doc::{DtFilesDoc, DtTableDoc};

    let table = |files: Option<DtFilesDoc>| DtTableDoc {
        name: "t".into(),
        containment_path: None,
        files,
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: None,
        rows: vec![],
    };

    for original in [
        table(None),
        table(Some(DtFilesDoc::All { all: true })),
        table(Some(DtFilesDoc::Paths { paths: vec!["a.xml".into(), "b.xml".into()] })),
    ] {
        let toml = toml::to_string_pretty(&original).expect("serialise");
        let back: DtTableDoc = toml::from_str(&toml).expect("deserialise");
        assert_eq!(back.files, original.files, "round-trip changed files:\n{toml}");
    }

    // Absent in the document means None — not "all" (the old meaning).
    let none: DtTableDoc = toml::from_str("name = \"T\"\nrestrict_to_current_chunk = false\ncondition = \"true\"\n")
        .expect("deserialise a doc with no files key");
    assert_eq!(none.files, None, "an absent files key is None");
}

/// A container definition round-trips: it is display-unit config in
/// `view_config`, so it travels through the generic config path (not a
/// dedicated document section), and the opaque filter JSON is carried
/// untouched. Seeded on the `reading` view (which already binds
/// `texts/main.xml`).
#[test]
fn container_config_round_trips_on_stable_handles() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    db.with_lifecycle_tx(|tx| {
        let view_id = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
            .expect("reading view exists");
        // The container definition is display-unit config in
        // `view_config`, so it round-trips via the generic config path.
        datei_store_build::ir::view_config::set(
            tx,
            view_id,
            &datei_store_build::ir::view_config::ViewConfigKey::ContainerElement,
            &"div".to_string(),
        )?;
        datei_store_build::ir::view_config::set(
            tx,
            view_id,
            &datei_store_build::ir::view_config::ViewConfigKey::ContainerFilterJson,
            &r#"[{"attr":"type","op":"eq","value":"chapter"}]"#.to_string(),
        )?;
        Ok(())
    })
    .expect("seed container");

    let exported = export(&mut db);

    // Apply the exported doc (wipe-and-rebuild) — fresh ids everywhere.
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");

    // Re-export: an identical document proves the path handles
    // re-resolved to valid fresh ids with no dangling references and the
    // opaque JSON survived byte-for-byte.
    let reexported = export(&mut db);
    assert_eq!(
        exported, reexported,
        "container config round-trips exactly through export → apply → export"
    );

    // Raw read-back, bypassing export_config. The container definition
    // is display-unit config: it round-trips through `view_config`.
    let conn = rusqlite::Connection::open(&db_path).expect("open raw");
    let container_element: String = conn
        .query_row(
            "SELECT vc.value FROM view_config vc JOIN views v ON v.id = vc.view_id \
             WHERE v.name = 'reading' AND vc.key = 'container.element'",
            [],
            |r| r.get(0),
        )
        .expect("container.element round-tripped through view_config");
    assert_eq!(container_element, "div");
    let container_filter: String = conn
        .query_row(
            "SELECT vc.value FROM view_config vc JOIN views v ON v.id = vc.view_id \
             WHERE v.name = 'reading' AND vc.key = 'container.filter_json'",
            [],
            |r| r.get(0),
        )
        .expect("container.filter_json round-tripped through view_config");
    assert!(
        container_filter.contains("chapter"),
        "container filter carried as opaque JSON: {container_filter}"
    );

    conn.close().unwrap();
    db.close().unwrap();
}

/// `{ all = false }` is a contradiction — apply must reject it, not read it
/// as All (the untagged enum captures the bool, and the import path refuses
/// the `false` case). Exercised through a full export/wipe/apply cycle.
#[test]
fn a_files_all_false_config_is_rejected_on_apply() {
    use datei_store_build::ir::config_doc::{DtFilesDoc, DtTableDoc};

    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    // A valid exported doc, with one table's files hand-edited to the
    // contradiction `{ all = false }`.
    let mut doc = export(&mut db);
    let table: &mut DtTableDoc = doc
        .views
        .iter_mut()
        .flat_map(|v| v.tables.iter_mut())
        .next()
        .expect("a table in the export");
    table.files = Some(DtFilesDoc::All { all: false });

    let err = db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc));
    assert!(
        err.is_err(),
        "apply must reject `files = {{ all = false }}`, not silently read it as All"
    );
}

/// Band definitions survive a backup and restore.
///
/// They are operator-authored configuration — guards, per-column values,
/// styles — and the only thing that says how a `file_driven` view
/// paints. A restore that dropped them brought the view back painting
/// `driven_grid::default_grid`: a plausible grid, not an empty one, so the
/// loss announced itself nowhere.
///
/// The driving file deliberately does *not* travel with them. It is a
/// loaded artefact, re-loaded rather than restored, and the bands
/// restore against whatever axis the re-loaded file declares — the same
/// way they behave across a re-load.
#[test]
fn band_definitions_round_trip_through_export_and_apply() {
    use datei_store_build::ir::driven_grid::{self, DrivenBandDef, DrivenGridDef};
    use datei_store_build::ir::dt_tables::DtCellDef;

    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let authored = DrivenGridDef {
        bands: vec![
            DrivenBandDef {
                name: "header".to_string(),
                guard: r#"alignment.kind == "ptr""#.to_string(),
                default_cell: Some(DtCellDef {
                    condition: "true".to_string(),
                    value_json: Some(r#"[{"type":"node"}]"#.to_string()),
                    style_json: Some(r#"{"font-weight":"bold"}"#.to_string()),
                }),
                cells: Vec::new(),
            },
            DrivenBandDef {
                name: "text".to_string(),
                guard: r#"alignment.kind == "link""#.to_string(),
                default_cell: None,
                // Positional, against an axis the driving file sizes.
                cells: vec![
                    DtCellDef {
                        condition: "true".to_string(),
                        value_json: Some(r#"[{"type":"text","value":"first"}]"#.to_string()),
                        style_json: None,
                    },
                    DtCellDef {
                        condition: r#"colName("wB") != """#.to_string(),
                        value_json: Some(r#"[{"type":"node"}]"#.to_string()),
                        style_json: Some(r##"{"color":"#333"}"##.to_string()),
                    },
                ],
            },
        ],
    };

    db.with_lifecycle_tx(|tx| {
        let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
            .expect("reading view exists");
        // Bands belong to a `file_driven` view — the save handler
        // refuses them for any other kind, so a test that authored them
        // on the seed's default would round-trip a state production
        // cannot produce.
        datei_store_build::ir::view_config::set(
            tx,
            vid,
            &datei_store_build::ir::view_config::ViewConfigKey::ViewDisplayUnitKind,
            &"file_driven".to_string(),
        )?;
        // The seed's config is written for a `file_based` view. Two
        // parts of it the write path refuses for a unit-paging kind:
        // a table restricted to the current chunk, and a Text slot,
        // neither of which has a single-file reading position.
        for (id, def) in datei_store_build::ir::dt_tables::list_tables(tx.conn(), vid)?
            .into_iter()
            .filter_map(|t| {
                datei_store_build::ir::dt_tables::get_definition(tx.conn(), t.id)
                    .ok()
                    .flatten()
                    .map(|d| (t.id, d))
            })
            .collect::<Vec<_>>()
        {
            datei_store_build::ir::dt_tables::save_definition(
                tx.conn(),
                id,
                &datei_store_build::ir::dt_tables::DtTableDef { restrict_to_current_chunk: false, ..def },
            )?;
        }
        for slot in datei_store_build::ir::page_setup::list_slots(tx.conn(), vid)?
            .into_iter()
            .filter(|s| s.kind == datei_store_build::ir::SlotKind::Text)
        {
            datei_store_build::ir::page_setup::set_slot_kind(
                tx.conn(),
                slot.id,
                datei_store_build::ir::SlotKind::Table,
                None,
            )?;
        }
        driven_grid::save_definition(tx.conn(), vid, &authored)?;
        Ok(())
    })
    .expect("save bands");

    let exported = export(&mut db);
    assert_eq!(exported.views[0].bands.len(), 2, "both band definitions reach the document");

    db.with_lifecycle_tx(|tx| datei_store_build::ir::config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");

    let restored = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("view survives the wipe");
            driven_grid::get_definition(tx.conn(), vid)
        })
        .expect("read back")
        .expect("a restored view has the bands it was saved with");

    assert_eq!(restored, authored, "guards, per-column overrides and styles all survive");
}

/// A view that never had bands does not gain them.
///
/// "No stored bands" and "one band painting every column" are the same
/// state — `driven_grid::default_grid` — so writing the default into the
/// document would make it indistinguishable from an operator choosing
/// to match it.
#[test]
fn a_view_with_no_bands_exports_none_and_restores_none() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let exported = export(&mut db);
    assert!(
        exported.views.iter().all(|v| v.bands.is_empty()),
        "an unconfigured view carries no bands"
    );

    db.with_lifecycle_tx(|tx| datei_store_build::ir::config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");

    let back = db
        .with_lifecycle_tx(|tx| {
            let vid =
                datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?.expect("view exists");
            datei_store_build::ir::driven_grid::get_definition(tx.conn(), vid)
        })
        .expect("read back");
    assert!(back.is_none(), "still unconfigured, still the default");
}

/// A document carrying bands for a view that cannot paint them is
/// refused, not absorbed.
///
/// Only a `file_driven` view has alignments for a band to paint. The
/// save endpoint refuses bands for any other kind, because rows no
/// printer reads and no tab shows are orphan state; a hand-edited
/// document naming the wrong view reaches the same place, so apply
/// stops on it too.
#[test]
fn applying_bands_to_a_view_that_cannot_paint_them_is_refused() {
    use datei_store_build::ir::driven_grid::DrivenBandDef;
    use datei_store_build::ir::dt_tables::DtCellDef;

    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    // The seed's view is `file_based`; hand the document bands anyway.
    let mut doc = export(&mut db);
    doc.views[0].bands = vec![DrivenBandDef {
        name: "text".to_string(),
        guard: "true".to_string(),
        default_cell: Some(DtCellDef {
            condition: "true".to_string(),
            value_json: Some(r#"[{"type":"node"}]"#.to_string()),
            style_json: None,
        }),
        cells: Vec::new(),
    }];

    let err = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("a view that cannot paint bands must not be given any");
    let message = format!("{err}");
    assert!(
        message.contains("band definitions") && message.contains("file_based"),
        "the error names the view's actual kind: {message}"
    );
}

/// A document whose band guard names a binding the context does not
/// bind is refused, not stored.
///
/// The printer evaluates a band guard with `node: None`, so a `node.*`
/// guard is false for every alignment and the band paints nothing at
/// all. The authoring surface has always rejected it; a document is
/// hand- and script-written, so it reaches the same place and gets the
/// same answer.
#[test]
fn applying_a_band_guard_outside_the_expression_surface_is_refused() {
    use datei_store_build::ir::driven_grid::DrivenBandDef;
    use datei_store_build::ir::dt_tables::DtCellDef;

    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let mut doc = export(&mut db);
    doc.views[0].config.push(datei_store_build::ir::config_doc::ConfigEntryDoc {
        key: "view.display_unit_kind".to_string(),
        value: "file_driven".to_string(),
    });
    // A unit-paging view has no single-file reading position, so the
    // seed's chunk-restricted table is refused before the bands are
    // reached — clear it so this test fails on the guard it is about.
    for table in &mut doc.views[0].tables {
        table.restrict_to_current_chunk = false;
    }
    doc.views[0].bands = vec![DrivenBandDef {
        name: "text".to_string(),
        // Unbound in a band guard: a band spans every column, so there
        // is no one node to name.
        guard: r#"node.name == "lg""#.to_string(),
        default_cell: Some(DtCellDef {
            condition: "true".to_string(),
            value_json: Some(r#"[{"type":"node"}]"#.to_string()),
            style_json: None,
        }),
        cells: Vec::new(),
    }];

    let err = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("a guard the printer cannot answer must not be stored");
    let message = format!("{err}");
    assert!(
        message.contains("reading") && message.contains("node"),
        "the error names the view and the offending binding: {message}"
    );
}

/// A refused apply leaves the project as the attempt found it.
///
/// `apply_config` wipes before it rebuilds, so a refusal part-way
/// through would be the worst of both. It runs in one transaction: the
/// wipe rolls back with the error, and the operator fixes the document
/// and runs it again — no teardown, no repair step.
#[test]
fn a_refused_apply_rolls_back_the_wipe() {
    use datei_store_build::ir::driven_grid::DrivenBandDef;
    use datei_store_build::ir::dt_tables::DtCellDef;

    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let good = export(&mut db);
    let before = good.views[0].config.len();

    let mut bad = good.clone();
    bad.views[0].config.push(datei_store_build::ir::config_doc::ConfigEntryDoc {
        key: "view.display_unit_kind".to_string(),
        value: "file_driven".to_string(),
    });
    for table in &mut bad.views[0].tables {
        table.restrict_to_current_chunk = false;
    }
    bad.views[0].bands = vec![DrivenBandDef {
        name: "text".to_string(),
        guard: r#"node.name == "lg""#.to_string(),
        default_cell: Some(DtCellDef {
            condition: "true".to_string(),
            value_json: Some(r#"[{"type":"node"}]"#.to_string()),
            style_json: None,
        }),
        cells: Vec::new(),
    }];

    db.with_lifecycle_tx(|tx| datei_store_build::ir::config_doc::apply_config(tx, PROJECT_ID, &bad))
        .expect_err("refused");

    // Everything the wipe would have destroyed is still there.
    let after = export(&mut db);
    assert_eq!(
        after.views[0].config.len(),
        before,
        "the view's configuration survived the refused apply"
    );
    assert_eq!(after.views.len(), good.views.len(), "and so did the views themselves");

    // And the corrected document applies, with no intervening step.
    db.with_lifecycle_tx(|tx| datei_store_build::ir::config_doc::apply_config(tx, PROJECT_ID, &good))
        .expect("the fixed document applies straight away");
}

/// Two tables with one name are refused.
///
/// The repeat is only visible across the set, so the whole view's
/// tables reach the validator in one call. Storage refuses it too, in
/// `create_table` — this pins the document-level answer, which is the
/// one that arrives before anything is written.
#[test]
fn applying_two_tables_with_one_name_is_refused() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let mut doc = export(&mut db);
    let twin = doc.views[0].tables[0].clone();
    doc.views[0].tables.push(twin);

    let err = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("two tables cannot share one name");
    let message = format!("{err}");
    assert!(
        message.contains("used by another table"),
        "the error is about the repeated name, not a raw constraint: {message}"
    );
}

/// A document carrying a slot, table, row or band name outside the name
/// rule is refused by apply, so restore cannot write one either.
#[test]
fn applying_a_name_outside_the_rule_is_refused() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);

    let refuses = |db: &mut IrDb, doc: &datei_store_build::ir::config_doc::ConfigDoc, what: &str| {
        let err = db
            .with_lifecycle_tx(|tx| datei_store_build::ir::config_doc::apply_config(tx, PROJECT_ID, doc))
            .expect_err(what);
        assert!(format!("{err}").contains("is invalid"), "{what}: {err}");
    };

    let mut doc = export(&mut db);
    doc.views[0].tables[0].name = "Main Text".into();
    refuses(&mut db, &doc, "table name");

    let mut doc = export(&mut db);
    doc.views[0].tables[0].rows[0].name = "Page Break".into();
    refuses(&mut db, &doc, "row name");

    let mut doc = export(&mut db);
    let slots = &mut doc.views[0].page_setup.as_mut().expect("page setup").slots;
    slots[0].name = "Main Text".into();
    refuses(&mut db, &doc, "slot name");

    let mut doc = export(&mut db);
    doc.views[0].bands = vec![datei_store_build::ir::driven_grid::DrivenBandDef {
        name: "Header Band".to_string(),
        guard: "true".to_string(),
        default_cell: None,
        cells: Vec::new(),
    }];
    refuses(&mut db, &doc, "band name");
}

fn custom_profile() -> datei_store_build::ir::search_profile::SearchProfile {
    datei_store_build::ir::search_profile::SearchProfile::from_toml(
        "version = 1\n[[rule]]\nelement = \"note\"\nkind = \"omit\"\n",
    )
    .expect("valid profile")
    .profile
}

#[test]
fn a_custom_search_profile_round_trips_through_the_document() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let profile = custom_profile();
    db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), &profile))
        .expect("store profile");

    let doc = export(&mut db);
    assert_eq!(doc.project.search_profile.as_ref(), Some(&profile));
    let text = toml::to_string(&doc).expect("serialise");
    let parsed: ConfigDoc = toml::from_str(&text).expect("deserialise");
    assert_eq!(doc, parsed);

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &parsed))
        .expect("apply");
    assert_eq!(db.get_search_profile().unwrap(), profile);
    assert_eq!(export(&mut db), doc);
    db.close().unwrap();
}

#[test]
fn a_document_without_a_search_profile_leaves_the_default_in_effect() {
    use datei_store_build::ir::search_profile::SearchProfile;
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    assert_eq!(doc.project.search_profile, None);
    let text = toml::to_string(&doc).expect("serialise");
    assert!(!text.contains("search_profile"));

    let profile = custom_profile();
    db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), &profile))
        .expect("store profile");
    doc.project.search_profile = None;
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    assert_eq!(db.get_search_profile().unwrap(), SearchProfile::default_profile());
    assert_eq!(export(&mut db).project.search_profile, None);
    db.close().unwrap();
}

#[test]
fn a_format_4_document_is_refused() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    doc.meta.config_format_version = 4;
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("must refuse");
    assert!(matches!(err, IrError::ConfigVersionMismatch { .. }), "{err:?}");
    db.close().unwrap();
}

#[test]
fn an_invalid_search_profile_aborts_the_apply() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    let mut doc = before.clone();
    let mut bad = custom_profile();
    bad.version = 9;
    doc.project.search_profile = Some(bad);

    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("must abort");
    assert!(matches!(err, IrError::SearchProfileInvalid(_)), "{err:?}");
    assert_eq!(export(&mut db), before, "the whole apply rolled back");
    db.close().unwrap();
}

fn put_view_config(conn: &rusqlite::Connection, vid: datei_store_build::ir::ViewId, key: &str, value: &str) {
    conn.execute(
        "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3) \
         ON CONFLICT (view_id, key) DO UPDATE SET value = excluded.value",
        rusqlite::params![vid.0, key, value],
    )
    .expect("upsert");
}

#[test]
fn invalid_search_segment_elements_abort_the_apply() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    for bad in ["[]", "[\"p q\"]", "not json"] {
        let mut doc = before.clone();
        doc.views[0]
            .config
            .push(ConfigEntryDoc { key: "search.segment_elements".into(), value: bad.into() });
        let err = db
            .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
            .expect_err("must abort");
        assert!(matches!(err, IrError::InvalidConfig(_)), "{bad}: {err:?}");
        assert_eq!(export(&mut db), before, "{bad}: the apply rolled back");
    }
    db.close().unwrap();
}

#[test]
fn search_view_keys_round_trip_through_the_config_document() {
    use datei_store_build::ir::view_config;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let names = vec!["listBibl".to_string(), "noSuchElement".to_string()];
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            put_view_config(tx.conn(), vid, "search.exclude", "true");
            put_view_config(
                tx.conn(),
                vid,
                "search.segment_elements",
                &serde_json::to_string(&names).unwrap(),
            );
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    // Reset first, so only the exported document can bring the values back.
    db.with_lifecycle_tx(|tx| {
        view_config::delete(tx, view_id, &view_config::ViewConfigKey::SearchExclude)?;
        view_config::delete(tx, view_id, &view_config::ViewConfigKey::SearchSegmentElements)
    })
    .expect("reset");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    db.with_lifecycle_tx(|tx| {
        assert!(view_config::resolve_search_excluded(tx.conn(), view_id)?);
        assert_eq!(view_config::resolve_search_segment_elements(tx.conn(), view_id)?, names);
        Ok(())
    })
    .expect("resolve");
}

const WORKED_EXAMPLES: &str = r#"[
  {"id":"books","name":"Books","element":"div","attr":{"name":"type","equals":"book"},"label":{"attribute":"ana"}},
  {"id":"chapters","name":"Chapters","element":"div","attr":{"name":"type","equals":"chapter"},"label":{"attribute":"xml:id"}},
  {"id":"verses","name":"verses","element":"ab","attr":{"name":"type","equals":"verse"},"label":{"attribute":"xml:id"},"snippets":{"mode":"context","tokens":8},"line_break":" / "},
  {"id":"lines","name":"Lines","element":"l","label":{"attribute":"xml:id"}},
  {"id":"initials","name":"Initials","element":"seg","attr":{"name":"type","equals":"Initiale"},"label":{"attribute":"subtype"},"snippets":{"mode":"off"}},
  {"id":"letters","name":"Letters","element":"div","attr":{"name":"type","equals":"letter"},"label":{"child":"head"},"snippets":{"mode":"element","max_chars":300}},
  {"id":"persons","name":"Persons","element":"persName","attr":{"name":"ref"},"label":{"attribute":"ref"}}
]"#;

#[test]
fn search_result_sets_round_trip_through_the_config_document() {
    use datei_store_build::ir::search_result_sets::{Label, Snippets};
    use datei_store_build::ir::view_config;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            assert!(view_config::resolve_search_result_sets(tx.conn(), vid)?.is_empty());
            put_view_config(tx.conn(), vid, "search.result_sets", WORKED_EXAMPLES);
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &view_config::ViewConfigKey::SearchResultSets))
        .expect("reset");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    db.with_lifecycle_tx(|tx| {
        let sets = view_config::resolve_search_result_sets(tx.conn(), view_id)?;
        let ids: Vec<&str> = sets.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["books", "chapters", "verses", "lines", "initials", "letters", "persons"]);
        let verses = &sets[2];
        assert_eq!(verses.line_break, " / ");
        assert_eq!(verses.condition.label, Some(Label::Attribute("xml:id".into())));
        assert_eq!(sets[5].condition.label, Some(Label::Child("head".into())));
        assert_eq!(sets[4].snippets, Snippets::Off {});
        assert_eq!(sets[6].condition.label, Some(Label::Attribute("ref".into())));
        assert_eq!(sets[6].condition.ancestor, None);
        // Defaults: context snippets of 8 tokens, a space line break.
        assert_eq!(sets[0].snippets, Snippets::Context { tokens: 8 });
        assert_eq!(sets[0].line_break, " ");
        Ok(())
    })
    .expect("resolve");
}

#[test]
fn invalid_search_result_sets_abort_the_apply() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    let mut doc = before.clone();
    doc.views[0].config.push(ConfigEntryDoc {
        key: "search.result_sets".into(),
        value: r#"[{"id":"a","name":"A","element":"p"},{"id":"a","name":"B","element":"p"}]"#.into(),
    });
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("must abort");
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    assert_eq!(export(&mut db), before, "the apply rolled back");
    db.close().unwrap();
}

const WHITESPACE_RULES: &str = r#"[
  {"after":"tei-lb","unless_own_text":"-$","unless_next":[{"selector":"tei-pb","text":"^[a-z]"},{"selector":"tei-lb"}],"look_past":["note","pb"]},
  {"after":"tei-seg"}
]"#;

#[test]
fn whitespace_rules_round_trip_through_the_config_document() {
    use datei_store_build::ir::view_config;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            put_view_config(tx.conn(), vid, "whitespace.rules", WHITESPACE_RULES);
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &view_config::ViewConfigKey::WhitespaceRules))
        .expect("reset");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    assert_eq!(export(&mut db), exported, "restore reproduces the export");
    db.with_lifecycle_tx(|tx| {
        let rules = view_config::resolve_whitespace_rules(tx.conn(), view_id)?;
        assert_eq!(rules.rules().len(), 2);
        let first = &rules.rules()[0];
        assert!(first.unless_own_text.is_some());
        assert_eq!(first.unless_next.len(), 2);
        let next = &first.unless_next[0];
        assert!(next.selector.is_some() && next.text.is_some());
        assert_eq!(first.look_past, ["note", "pb"]);
        Ok(())
    })
    .expect("resolve");
    db.close().unwrap();
}

#[test]
fn invalid_whitespace_rules_abort_the_apply() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    for bad in [
        r#"[{"after":"tei-lb","unless_own_text":"("}]"#,
        r#"[{"after":"tei-lb > > ("}]"#,
        r#"[{"after":"  "}]"#,
        r#"[{"after":"tei-lb","look_past":["tei-anchor"]}]"#,
        "not json",
    ] {
        let mut doc = before.clone();
        doc.views[0]
            .config
            .push(ConfigEntryDoc { key: "whitespace.rules".into(), value: bad.into() });
        let pre_check = config_doc::validate_definitions(&doc).expect_err("must be refused");
        assert!(matches!(pre_check, IrError::InvalidConfig(_)), "{bad}: {pre_check:?}");
        let err = db
            .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
            .expect_err("must abort");
        assert!(matches!(err, IrError::InvalidConfig(_)), "{bad}: {err:?}");
        assert_eq!(export(&mut db), before, "{bad}: the apply rolled back");
    }
    db.close().unwrap();
}

const TEXT_FROM_ATTRIBUTE: &str = r#"[{"element":"w","attribute":"norm"},{"element":"pc","attribute":"xml:norm"}]"#;

#[test]
fn text_from_attribute_round_trips_through_the_config_document() {
    use datei_store_build::ir::view_config;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            put_view_config(tx.conn(), vid, "text.from_attribute", TEXT_FROM_ATTRIBUTE);
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &view_config::ViewConfigKey::TextFromAttribute))
        .expect("reset");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    assert_eq!(export(&mut db), exported, "restore reproduces the export");
    db.with_lifecycle_tx(|tx| {
        let rules = view_config::resolve_text_from_attribute(tx.conn(), view_id)?;
        assert_eq!(rules.len(), 2);
        assert_eq!((rules[0].element.as_str(), rules[0].attribute.as_str()), ("w", "norm"));
        assert_eq!(rules[1].attribute, "xml:norm");
        Ok(())
    })
    .expect("resolve");
    db.close().unwrap();
}

#[test]
fn invalid_text_from_attribute_aborts_the_apply_naming_the_rule() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    for (bad, names) in [
        (r#"[{"element":"","attribute":"norm"}]"#, "element"),
        (r#"[{"element":"w","attribute":""}]"#, "attribute"),
        (r#"[{"element":"w x","attribute":"norm"}]"#, "w x"),
        (r#"[{"element":"w","attribute":"no rm"}]"#, "no rm"),
        (
            r#"[{"element":"w","attribute":"norm"},{"element":"w","attribute":"reg"}]"#,
            "\"w\" has more than one rule",
        ),
        ("not json", "text.from_attribute"),
    ] {
        let mut doc = before.clone();
        let view_name = doc.views[0].name.clone();
        doc.views[0]
            .config
            .push(ConfigEntryDoc { key: "text.from_attribute".into(), value: bad.into() });
        let pre_check = config_doc::validate_definitions(&doc).expect_err("must be refused");
        let IrError::InvalidConfig(message) = &pre_check else {
            panic!("{bad}: {pre_check:?}");
        };
        assert!(message.contains(&view_name), "{bad}: {message}");
        assert!(message.contains(names), "{bad}: {message}");
        let err = db
            .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
            .expect_err("must abort");
        assert!(matches!(err, IrError::InvalidConfig(_)), "{bad}: {err:?}");
        assert_eq!(export(&mut db), before, "{bad}: the apply rolled back");
    }
    db.close().unwrap();
}

const REFERENCE_ROWS: &str = r#"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"},"condition":"true"},{"selector":"tei-ref","entry":{"type":"id_rule","pattern":"^(.*)-x$","replacement":"$1"},"link":{"type":"number","at":"end"},"back_link":{"at":"end","text":"↩","label":"Back to note {n}"}},{"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"sign","at":"start","text":"{{n}}","label":"Go to {@xml:id}"}}]"#;

#[test]
fn reference_rows_round_trip_through_the_config_document() {
    use datei_store_build::ir::view_config;
    use datei_store_build::processing::link_text::LinkText;
    use datei_store_build::processing::references::{CompiledBackLink, CompiledLink, CompiledSign};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            put_view_config(tx.conn(), vid, "links.references", REFERENCE_ROWS);
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &view_config::ViewConfigKey::LinksReferences))
        .expect("reset");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    assert_eq!(export(&mut db), exported, "restore reproduces the export");
    db.with_lifecycle_tx(|tx| {
        let rows = view_config::resolve_reference_rows(tx.conn(), view_id)?;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].condition.as_ref().map(|c| c.source.as_str()), Some("true"));
        assert_eq!(
            rows[2].link,
            CompiledLink::Sign(CompiledSign {
                at: datei_store_build::config::LinkAt::Start,
                text: LinkText::parse("{{n}}").unwrap(),
                label: LinkText::parse("Go to {@xml:id}").unwrap(),
            })
        );
        assert_eq!(
            rows[1].back_link,
            Some(CompiledBackLink {
                at: datei_store_build::config::LinkAt::End,
                text: LinkText::parse("↩").unwrap(),
                label: LinkText::parse("Back to note {n}").unwrap(),
            })
        );
        Ok(())
    })
    .expect("resolve");
    db.close().unwrap();
}

#[test]
fn invalid_reference_rows_abort_the_apply() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    for bad in [
        r#"[{"selector":"tei-ref > > (","entry":{"type":"pointer"},"link":{"type":"content"}}]"#,
        r#"[{"selector":"tei-ref","entry":{"type":"id_rule","pattern":"(","replacement":""},"link":{"type":"content"}}]"#,
        r#"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩","label":" "}}]"#,
        r#"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"sign","at":"end","text":"{n}","label":"Go"}}]"#,
        r#"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩","label":"Back {@ n}"}}]"#,
        "not json",
    ] {
        let mut doc = before.clone();
        doc.views[0]
            .config
            .push(ConfigEntryDoc { key: "links.references".into(), value: bad.into() });
        let pre_check = config_doc::validate_definitions(&doc).expect_err("must be refused");
        assert!(matches!(pre_check, IrError::InvalidConfig(_)), "{bad}: {pre_check:?}");
        let err = db
            .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
            .expect_err("must abort");
        assert!(matches!(err, IrError::InvalidConfig(_)), "{bad}: {err:?}");
        assert_eq!(export(&mut db), before, "{bad}: the apply rolled back");
    }
    db.close().unwrap();
}

#[test]
fn a_sign_field_with_the_number_is_refused_naming_the_view_and_row() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    doc.views[0].config.push(ConfigEntryDoc {
        key: "links.references".into(),
        value: r#"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"}},{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"sign","at":"end","text":"→","label":"Go to {n}"}}]"#.into(),
    });
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("must abort")
        .to_string();
    assert!(err.contains(&doc.views[0].name), "{err}");
    assert!(err.contains("reference row 1"), "{err}");
    assert!(err.contains("link.label"), "{err}");
    db.close().unwrap();
}

#[test]
fn a_config_without_whitespace_rules_restores_to_the_empty_set() {
    use datei_store_build::ir::view_config;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    db.with_lifecycle_tx(|tx| {
        let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
            .expect("reading view exists");
        assert!(view_config::resolve_whitespace_rules(tx.conn(), vid)?.is_empty());
        Ok(())
    })
    .expect("resolve");
    db.close().unwrap();
}

#[test]
fn a_view_named_search_aborts_the_apply() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    // Apply wipes every view before it reaches this one, so an unchanged
    // export proves the rollback.
    for reserved in ["search", "Search"] {
        let mut doc = before.clone();
        doc.views[0].name = reserved.into();

        let err = db
            .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
            .expect_err("must abort");
        assert!(
            matches!(&err, IrError::ReservedViewName { name } if name == reserved),
            "{err:?}"
        );
        assert_eq!(export(&mut db), before, "the apply rolled back");
    }
    db.close().unwrap();
}

#[test]
fn a_non_bool_search_exclude_aborts_the_apply() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    let mut doc = before.clone();
    doc.views[0]
        .config
        .push(ConfigEntryDoc { key: "search.exclude".into(), value: "maybe".into() });

    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("must abort");
    assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
    assert_eq!(export(&mut db), before, "the apply rolled back");
    db.close().unwrap();
}

/// A `link` value part with every field, a nested `attribute_ref` and a
/// `durable_id`.
const LINK_VALUE: &str = r##"[{"type":"link","href":[{"type":"text","value":"#"},{"type":"durable_id"}],"text":[{"type":"attribute_ref","attribute":"n"}],"target":[{"type":"text","value":"_blank"}],"title":[{"type":"text","value":"go"}]}]"##;

/// A `link` inside a `link`.
const NESTED_LINK_VALUE: &str = r##"[{"type":"link","text":[{"type":"link","href":[{"type":"text","value":"#"}]}]}]"##;

/// Make view 0 a `file_driven` view the band and table writers accept.
fn make_view_driven(doc: &mut ConfigDoc) {
    doc.views[0].config.push(ConfigEntryDoc {
        key: "view.display_unit_kind".to_string(),
        value: "file_driven".to_string(),
    });
    for table in &mut doc.views[0].tables {
        table.restrict_to_current_chunk = false;
    }
    // A unit-paging view has no single-file reading position, so a
    // `text` slot does not fit it.
    let table = doc.views[0].tables[0].name.clone();
    for slot in &mut doc.views[0].page_setup.as_mut().expect("page setup").slots {
        if slot.kind == "text" {
            slot.kind = "table".to_string();
            slot.dt_table = Some(table.clone());
        }
    }
}

fn band_with_value(value_json: &str) -> datei_store_build::ir::driven_grid::DrivenBandDef {
    datei_store_build::ir::driven_grid::DrivenBandDef {
        name: "text".to_string(),
        guard: "true".to_string(),
        default_cell: Some(datei_store_build::ir::dt_tables::DtCellDef {
            condition: "true".to_string(),
            value_json: Some(value_json.to_string()),
            style_json: None,
        }),
        cells: Vec::new(),
    }
}

/// A table cell and a band cell holding a `link` survive backup and
/// restore unchanged.
#[test]
fn link_cells_round_trip_through_export_and_apply() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let mut doc = export(&mut db);
    make_view_driven(&mut doc);
    doc.views[0].tables[0].rows[0].cells[0].value_json = Some(LINK_VALUE.to_string());
    doc.views[0].bands = vec![band_with_value(LINK_VALUE)];

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    let restored = export(&mut db);

    assert_eq!(restored.views[0].tables, doc.views[0].tables);
    assert_eq!(restored.views[0].bands, doc.views[0].bands);
}

/// A `link` inside a `link` is refused before anything is written, and
/// the refusal names the table.
#[test]
fn a_nested_link_in_a_table_cell_is_refused_naming_the_table() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let good = export(&mut db);
    let mut bad = good.clone();
    let table_name = bad.views[0].tables[0].name.clone();
    bad.views[0].tables[0].rows[0].cells[0].value_json = Some(NESTED_LINK_VALUE.to_string());

    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
        .expect_err("a link inside a link must be refused");
    let message = format!("{err}");
    assert!(
        message.contains(&format!("table `{table_name}`")) && message.contains("link"),
        "the error names the table and the finding: {message}"
    );
    assert_eq!(export(&mut db), good, "the project is unchanged");
}

/// The same refusal for a band cell, naming the view.
#[test]
fn a_nested_link_in_a_band_cell_is_refused_naming_the_view() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(".tei-ir.sqlite");
    let mut db = IrDb::open(&db_path).expect("open");
    seed_config(&mut db);

    let good = export(&mut db);
    let mut bad = good.clone();
    make_view_driven(&mut bad);
    bad.views[0].bands = vec![band_with_value(NESTED_LINK_VALUE)];

    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
        .expect_err("a link inside a link must be refused");
    let message = format!("{err}");
    assert!(
        message.contains("view `reading`") && message.contains("link"),
        "the error names the view and the finding: {message}"
    );
    assert_eq!(export(&mut db), good, "the project is unchanged");
}

fn item_doc(row_index: u32, col_start: u32, col_span: u32, row_span: u32) -> ItemDoc {
    ItemDoc {
        row_index,
        col_start,
        col_span,
        row_span,
        slot_name: None,
        hideable: false,
        toggle_label: String::new(),
    }
}

/// A seeded project whose first view's grid is replaced by `items`.
fn doc_with_items(db: &mut IrDb, items: Vec<ItemDoc>) -> ConfigDoc {
    let mut doc = export(db);
    doc.views[0].page_setup.as_mut().expect("page setup exported").items = items;
    doc
}

#[test]
fn row_spans_round_trip_and_a_document_without_one_applies_span_one() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let doc = doc_with_items(&mut db, vec![item_doc(0, 0, 6, 2), item_doc(0, 6, 6, 1), item_doc(1, 6, 6, 1)]);
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    let reexported = export(&mut db);
    assert_eq!(reexported, doc);

    let toml = toml::to_string(&doc).expect("serialise");
    assert_eq!(toml.matches("row_span").count(), 1, "span 1 is not written");
    let omitted = toml.replace("row_span = 2\n", "");
    let parsed: ConfigDoc = toml::from_str(&omitted).expect("parse");
    let items = &parsed.views[0].page_setup.as_ref().unwrap().items;
    assert!(items.iter().all(|i| i.row_span == 1));
    db.close().unwrap();
}

#[test]
fn a_grid_with_a_bad_row_span_is_refused_before_writing() {
    let cases = [
        ("row span below 1", vec![item_doc(0, 0, 12, 0)]),
        ("a hole", vec![item_doc(0, 0, 6, 1)]),
        ("past column 12", vec![item_doc(0, 6, 12, 1)]),
        ("span 0 columns", vec![item_doc(0, 0, 0, 1)]),
        (
            "overlap",
            vec![item_doc(0, 0, 12, 2), item_doc(1, 0, 6, 1), item_doc(1, 6, 6, 1)],
        ),
    ];
    for (label, items) in cases {
        let dir = TempDir::new().expect("tempdir");
        let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
        seed_config(&mut db);
        let before = export(&mut db);
        let bad = doc_with_items(&mut db, items);
        let err = db
            .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
            .expect_err(label);
        assert!(matches!(err, IrError::InvalidConfig(_)), "{label}: {err:?}");
        assert_eq!(before, export(&mut db), "{label}: state must be unchanged");
        db.close().unwrap();
    }
}

#[test]
fn a_grid_whose_last_row_is_fully_covered_by_a_span_round_trips() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    db.with_lifecycle_tx(|tx| {
        let view_id = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "spanned", "Spanned")?;
        datei_store_build::ir::page_setup::seed_default(tx.conn(), view_id)?;
        datei_store_build::ir::page_setup::add_row_below(tx.conn(), view_id, 0)?;
        let first = datei_store_build::ir::page_setup::list_grid_items(tx.conn(), view_id)?[0].id;
        datei_store_build::ir::page_setup::set_row_span(tx.conn(), view_id, first, 2)
    })
    .expect("build the spanned grid");
    let doc = export(&mut db);
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    assert_eq!(export(&mut db), doc);
    db.close().unwrap();
}

#[test]
fn hideable_and_toggle_label_round_trip_and_absent_fields_read_as_off() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut hidden = item_doc(0, 6, 6, 1);
    hidden.hideable = true;
    hidden.toggle_label = "Notes".to_string();
    let doc = doc_with_items(&mut db, vec![item_doc(0, 0, 6, 1), hidden]);
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    let reexported = export(&mut db);
    assert_eq!(reexported, doc);
    let items = &reexported.views[0].page_setup.as_ref().unwrap().items;
    assert!(!items[0].hideable);
    assert_eq!(items[0].toggle_label, "");
    assert!(items[1].hideable);
    assert_eq!(items[1].toggle_label, "Notes");

    let plain: ItemDoc = toml::from_str("row_index = 0\ncol_start = 0\ncol_span = 12\n").expect("deserialise");
    assert!(!plain.hideable);
    assert_eq!(plain.toggle_label, "");
    db.close().unwrap();
}

/// Every member of a field definition, and a second field of another type.
const FINDER_FIELDS: &str = r#"[
  {"id":"date","name":"Datum","type":"date","element":"date",
   "attr":{"name":"when"},
   "ancestor":"correspAction","ancestor_attr":{"name":"type","equals":"sent"},
   "value":{"attribute":"when"},"regex":"^(\\d{4})",
   "filterable":true,"sortable":true,"shown":true},
  {"id":"correspondent","name":"Korrespondenz","type":"text","element":"persName",
   "ancestor":"correspAction","value":"text","collation":"de",
   "filterable":true,"sortable":true,"shown":true}
]"#;

fn finder_entry(key: &str, value: &str) -> ConfigEntryDoc {
    ConfigEntryDoc { key: key.into(), value: value.into() }
}

/// Apply `doc`, expect an `InvalidConfig` refusal, check the apply rolled
/// back, and return the message.
fn assert_apply_refused(db: &mut IrDb, doc: &ConfigDoc, what: &str) -> String {
    let before = export(db);
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, doc))
        .expect_err(what);
    let IrError::InvalidConfig(message) = err else {
        panic!("{what}: {err:?}");
    };
    assert_eq!(export(db), before, "{what}: the apply rolled back");
    message
}

#[test]
fn finder_keys_round_trip_through_the_config_document() {
    use datei_store_build::ir::view_config;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            put_view_config(tx.conn(), vid, "finder.label", "Briefe finden");
            put_view_config(tx.conn(), vid, "finder.page_size", "25");
            put_view_config(tx.conn(), vid, "finder.unavailable", "hide");
            put_view_config(tx.conn(), vid, "finder.layout", "stacked");
            put_view_config(tx.conn(), vid, "finder.free_text", "Freitext");
            put_view_config(tx.conn(), vid, "finder.count_label", "Briefe");
            put_view_config(tx.conn(), vid, "finder.fields", FINDER_FIELDS);
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| {
        for key in [
            view_config::ViewConfigKey::FinderLabel,
            view_config::ViewConfigKey::FinderPageSize,
            view_config::ViewConfigKey::FinderUnavailable,
            view_config::ViewConfigKey::FinderLayout,
            view_config::ViewConfigKey::FinderFreeText,
            view_config::ViewConfigKey::FinderCountLabel,
            view_config::ViewConfigKey::FinderFields,
        ] {
            view_config::delete(tx, view_id, &key)?;
        }
        Ok(())
    })
    .expect("reset");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    assert_eq!(export(&mut db), exported, "restore reproduces the export");
    db.with_lifecycle_tx(|tx| {
        let finder = view_config::resolve_finder(tx.conn(), view_id)?.expect("a finder");
        assert_eq!(finder.label, "Briefe finden");
        assert_eq!(finder.page_size, 25);
        assert_eq!(finder.unavailable, view_config::Unavailable::Hide);
        assert_eq!(finder.layout, view_config::FinderLayout::Stacked);
        assert_eq!(finder.free_text.as_deref(), Some("Freitext"));
        assert_eq!(finder.count_label.as_deref(), Some("Briefe"));
        let fields = view_config::resolve_finder_fields(tx.conn(), view_id)?;
        assert_eq!(fields.len(), 2);
        let date = &fields[0];
        assert_eq!(date.regex.as_deref(), Some(r"^(\d{4})"));
        assert_eq!(date.condition.ancestor_attr.as_ref().map(|a| a.name.as_str()), Some("type"));
        assert_eq!(fields[1].collation.as_deref(), Some("de"));
        Ok(())
    })
    .expect("resolve");
    db.close().unwrap();
}

#[test]
fn panel_keys_round_trip_through_the_config_document() {
    use datei_store_build::ir::view_config;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            put_view_config(tx.conn(), vid, "panel.table", "register");
            put_view_config(tx.conn(), vid, "panel.label", "Verzeichnis");
            put_view_config(tx.conn(), vid, "panel.filter_label", "Namen filtern");
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| {
        for key in [
            view_config::ViewConfigKey::PanelTable,
            view_config::ViewConfigKey::PanelLabel,
            view_config::ViewConfigKey::PanelFilterLabel,
        ] {
            view_config::delete(tx, view_id, &key)?;
        }
        Ok(())
    })
    .expect("reset");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    assert_eq!(export(&mut db), exported, "restore reproduces the export");
    db.with_lifecycle_tx(|tx| {
        assert_eq!(
            view_config::resolve_panel_table(tx.conn(), view_id)?.as_deref(),
            Some("register")
        );
        assert_eq!(
            view_config::resolve_panel_label(tx.conn(), view_id)?.as_deref(),
            Some("Verzeichnis")
        );
        assert_eq!(
            view_config::resolve_panel_filter_label(tx.conn(), view_id)?.as_deref(),
            Some("Namen filtern")
        );
        Ok(())
    })
    .expect("resolve");
    db.close().unwrap();
}

#[test]
fn a_panel_table_naming_no_table_or_a_table_without_rows_is_reported() {
    use datei_store_build::ir::{dt_tables, view_config};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let problems = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            assert!(view_config::panel_table_problems(tx.conn())?.is_empty());
            put_view_config(tx.conn(), vid, "panel.table", "nirgends");
            let missing = view_config::panel_table_problems(tx.conn())?;
            dt_tables::create_table(tx.conn(), vid, "nirgends")?;
            let empty = view_config::panel_table_problems(tx.conn())?;
            Ok((missing, empty))
        })
        .expect("report");
    assert_eq!(problems.0.len(), 1, "{:?}", problems.0);
    assert!(problems.0[0].contains("names no table"), "{:?}", problems.0);
    assert_eq!(problems.1.len(), 1, "{:?}", problems.1);
    assert!(problems.1[0].contains("has no rows"), "{:?}", problems.1);
    db.close().unwrap();
}

#[test]
fn malformed_finder_fields_abort_the_apply() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    for bad in [
        "not json",
        r#"[{"id":"A b","name":"x","type":"text","element":"p","value":"text","filterable":false,"sortable":false,"shown":true}]"#,
        r#"[{"id":"a","name":"x","type":"text","element":"p","value":"text","filterable":true,"sortable":false,"shown":true}]"#,
    ] {
        let mut doc = before.clone();
        doc.views[0].config.push(finder_entry("finder.fields", bad));
        let pre_check = config_doc::validate_definitions(&doc).expect_err("must be refused");
        assert!(matches!(pre_check, IrError::InvalidConfig(_)), "{bad}: {pre_check:?}");
        let message = assert_apply_refused(&mut db, &doc, bad);
        assert!(message.contains("finder.fields"), "{message}");
    }
    db.close().unwrap();
}

#[test]
fn one_field_id_has_one_type_across_views_in_either_order() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    let as_type = |kind: &str, extra: &str| {
        format!(
            r#"[{{"id":"when","name":"When","type":"{kind}","element":"date","value":{{"attribute":"when"}},
            "filterable":false,"sortable":false,"shown":true{extra}}}]"#
        )
    };
    for (first, second) in [(0, 1), (1, 0)] {
        let mut doc = before.clone();
        doc.views[first]
            .config
            .push(finder_entry("finder.fields", &as_type("date", "")));
        doc.views[second]
            .config
            .push(finder_entry("finder.fields", &as_type("number", "")));
        let first_name = doc.views[first].name.clone();
        let second_name = doc.views[second].name.clone();
        // The document's view order decides which view is met first.
        doc.views.sort_by_key(|v| v.name != first_name);
        let IrError::InvalidConfig(message) = config_doc::validate_definitions(&doc).expect_err("must be refused")
        else {
            panic!("wrong error");
        };
        let expected =
            format!("field \"when\" has type date in view {first_name:?} and type number in view {second_name:?}");
        assert!(message.contains(&expected), "{expected} in {message}");
        assert_apply_refused(&mut db, &doc, "two types");
    }
    // The same id with the same type in two views is accepted.
    let mut doc = before.clone();
    for view in &mut doc.views {
        view.config.push(finder_entry("finder.fields", &as_type("date", "")));
    }
    config_doc::validate_definitions(&doc).expect("one type");
    db.close().unwrap();
}

#[test]
fn a_finder_on_a_whole_or_file_driven_view_is_refused() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    let kinds: [(&str, Vec<ConfigEntryDoc>); 2] = [
        ("whole", vec![finder_entry("view.chunking", "none")]),
        ("file-driven", vec![finder_entry("view.display_unit_kind", "file_driven")]),
    ];
    for (what, kind) in &kinds {
        for finder in [
            vec![
                finder_entry("finder.label", "Finden"),
                finder_entry("finder.page_size", "10"),
            ],
            vec![finder_entry("finder.fields", FINDER_FIELDS)],
        ] {
            let mut doc = before.clone();
            doc.views[1].config.extend(kind.clone());
            doc.views[1].config.extend(finder);
            let message = assert_apply_refused(&mut db, &doc, what);
            assert!(
                message.contains("finder.label and finder.fields need a file-based view with chunks"),
                "{what}: {message}"
            );
        }
    }
    db.close().unwrap();
}

#[test]
fn a_finder_label_needs_a_valid_page_size() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);

    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("finder.label", "Finden"));
    let message = assert_apply_refused(&mut db, &doc, "label without page size");
    assert!(message.contains("finder.page_size"), "{message}");

    for bad in ["0", "-3", "2.5", "many", ""] {
        let mut doc = before.clone();
        doc.views[0].config.push(finder_entry("finder.label", "Finden"));
        doc.views[0].config.push(finder_entry("finder.page_size", bad));
        let message = assert_apply_refused(&mut db, &doc, bad);
        assert!(message.contains("finder.page_size"), "{bad}: {message}");
    }

    // A page size is checked whether or not a label is set.
    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("finder.page_size", "0"));
    let message = assert_apply_refused(&mut db, &doc, "page size without label");
    assert!(message.contains("finder.page_size"), "{message}");
    db.close().unwrap();
}

#[test]
fn finder_free_text_needs_a_label() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);

    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("finder.free_text", "Freitext"));
    let message = assert_apply_refused(&mut db, &doc, "free text without label");
    assert!(message.contains("finder.free_text needs finder.label"), "{message}");
    db.close().unwrap();
}

#[test]
fn finder_count_label_needs_a_label() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);

    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("finder.count_label", "Briefe"));
    let message = assert_apply_refused(&mut db, &doc, "count label without label");
    assert!(message.contains("finder.count_label needs finder.label"), "{message}");
    db.close().unwrap();
}

#[test]
fn a_scoped_result_name_needs_a_scoped_label() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);

    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("search.scoped_result_name", "a letter"));
    let message = assert_apply_refused(&mut db, &doc, "result name without label");
    assert!(
        message.contains("search.scoped_result_name needs search.scoped_label"),
        "{message}"
    );
    db.close().unwrap();
}

#[test]
fn finder_unavailable_is_validated_and_needs_a_label() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    let view = before.views[0].name.clone();

    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("finder.label", "Finden"));
    doc.views[0].config.push(finder_entry("finder.page_size", "10"));
    doc.views[0].config.push(finder_entry("finder.unavailable", "vanish"));
    let message = assert_apply_refused(&mut db, &doc, "invalid unavailable");
    assert!(message.contains("finder.unavailable"), "{message}");
    assert!(message.contains(&format!("{view:?}")), "{message}");

    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("finder.unavailable", "hide"));
    let message = assert_apply_refused(&mut db, &doc, "unavailable without label");
    assert!(message.contains("finder.unavailable needs finder.label"), "{message}");
    db.close().unwrap();
}

#[test]
fn view_unit_nav_is_validated_on_apply_and_on_set() {
    use datei_store_build::ir::view_config::{self, UnitNav, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    let view = before.views[0].name.clone();

    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("view.unit_nav", "gone"));
    let message = assert_apply_refused(&mut db, &doc, "invalid unit_nav");
    assert!(message.contains("view.unit_nav"), "{message}");
    assert!(message.contains(&format!("{view:?}")), "{message}");

    let view_id = db
        .with_lifecycle_tx(|tx| datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), &view))
        .expect("lookup")
        .expect("view exists");
    let read = |db: &mut IrDb| {
        db.with_lifecycle_tx(|tx| view_config::resolve_unit_nav(tx.conn(), view_id))
            .expect("resolve")
    };
    assert_eq!(read(&mut db), UnitNav::Shown);
    db.with_lifecycle_tx(|tx| view_config::set(tx, view_id, &ViewConfigKey::ViewUnitNav, &"hidden".to_string()))
        .expect("set hidden");
    assert_eq!(read(&mut db), UnitNav::Hidden);
    let refused =
        db.with_lifecycle_tx(|tx| view_config::set(tx, view_id, &ViewConfigKey::ViewUnitNav, &"gone".to_string()));
    assert!(refused.is_err(), "an unknown view.unit_nav is refused");
    assert_eq!(read(&mut db), UnitNav::Hidden);
    db.close().unwrap();
}

#[test]
fn finder_layout_is_validated_and_needs_a_label() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);
    let view = before.views[0].name.clone();

    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("finder.label", "Finden"));
    doc.views[0].config.push(finder_entry("finder.page_size", "10"));
    doc.views[0].config.push(finder_entry("finder.layout", "diagonal"));
    let message = assert_apply_refused(&mut db, &doc, "invalid layout");
    assert!(message.contains("finder.layout"), "{message}");
    assert!(message.contains(&format!("{view:?}")), "{message}");

    let mut doc = before.clone();
    doc.views[0].config.push(finder_entry("finder.layout", "stacked"));
    let message = assert_apply_refused(&mut db, &doc, "layout without label");
    assert!(message.contains("finder.layout needs finder.label"), "{message}");

    db.with_lifecycle_tx(|tx| {
        let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
            .expect("reading view exists");
        let err = view_config::set(tx, vid, &ViewConfigKey::FinderLayout, &"diagonal".to_string())
            .expect_err("unknown layout");
        let IrError::InvalidConfig(message) = err else {
            panic!("expected InvalidConfig, got {err:?}");
        };
        assert!(message.contains("finder.layout"), "{message}");
        assert!(message.contains(&format!("{view:?}")), "{message}");
        view_config::set(tx, vid, &ViewConfigKey::FinderLayout, &"stacked".to_string())?;
        Ok(())
    })
    .expect("set");
    db.close().unwrap();
}

#[test]
fn finder_keys_are_checked_per_key_on_set() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    db.with_lifecycle_tx(|tx| {
        let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
            .expect("reading view exists");
        for bad in ["0", "-1", "1.5", "x"] {
            let err = view_config::set(tx, vid, &ViewConfigKey::FinderPageSize, &bad.to_string()).expect_err(bad);
            assert!(matches!(err, IrError::InvalidConfig(_)), "{bad}: {err:?}");
        }
        let err =
            view_config::set(tx, vid, &ViewConfigKey::FinderFields, &"nope".to_string()).expect_err("fields syntax");
        assert!(matches!(err, IrError::InvalidConfig(_)), "{err:?}");
        view_config::set(tx, vid, &ViewConfigKey::FinderPageSize, &"7".to_string())?;
        view_config::set(tx, vid, &ViewConfigKey::FinderFields, &FINDER_FIELDS.to_string())?;
        // Fields without a label: no finder, the fields stay readable.
        assert_eq!(view_config::resolve_finder(tx.conn(), vid)?, None);
        assert_eq!(view_config::resolve_finder_fields(tx.conn(), vid)?.len(), 2);
        // A blank label reads as no finder.
        view_config::set(tx, vid, &ViewConfigKey::FinderLabel, &"   ".to_string())?;
        assert_eq!(view_config::resolve_finder(tx.conn(), vid)?, None);
        Ok(())
    })
    .expect("set");
    db.close().unwrap();
}

#[test]
fn fields_without_a_label_and_a_label_without_fields_are_accepted() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let before = export(&mut db);

    let mut fields_only = before.clone();
    fields_only.views[0].config.push(finder_entry("finder.fields", FINDER_FIELDS));
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &fields_only))
        .expect("fields without a label");

    let mut label_only = before.clone();
    label_only.views[0].config.push(finder_entry("finder.label", "Finden"));
    label_only.views[0].config.push(finder_entry("finder.page_size", "10"));
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &label_only))
        .expect("a label without fields");
    db.close().unwrap();
}

#[test]
fn a_slot_without_unreached_entries_restores_as_show() {
    let slot: datei_store_build::ir::config_doc::SlotDoc = toml::from_str(
        "name = \"s\"\nignore_chunk_boundaries = false\ndom_equivalent = true\n\
         keep_only_targets_of_chunk_refs = false\nkeep_only_sources_linking_to_chunk = false\n\
         picker_element = \"note\"\n",
    )
    .expect("deserialise");
    assert_eq!(slot.unreached_entries, datei_store_build::ir::UnreachedEntries::Show);
}

#[test]
fn shortcode_round_trips_and_an_absent_one_removes_the_row() {
    use datei_ports::Shortcode;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let code: Shortcode = "086A".parse().unwrap();
    db.with_lifecycle_tx(|tx| IrDb::set_shortcode_in_conn(tx.conn(), &code))
        .expect("set");

    let exported = export(&mut db);
    assert_eq!(exported.meta.shortcode.as_deref(), Some("086A"));
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    let stored = db.with_lifecycle_tx(|tx| IrDb::get_shortcode_in_conn(tx.conn())).expect("get");
    assert_eq!(stored, Some(code));

    let mut without = exported.clone();
    without.meta.shortcode = None;
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &without))
        .expect("apply");
    let stored = db.with_lifecycle_tx(|tx| IrDb::get_shortcode_in_conn(tx.conn())).expect("get");
    assert_eq!(stored, None);
}

#[test]
fn a_malformed_shortcode_and_a_format_6_document_are_refused() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let good = export(&mut db);

    let mut bad = good.clone();
    bad.meta.shortcode = Some("086a".into());
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
        .expect_err("must refuse");
    assert!(matches!(err, IrError::InvalidConfig(_)), "got {err:?}");

    let mut old = good;
    old.meta.config_format_version = 6;
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &old))
        .expect_err("must refuse");
    assert!(matches!(err, IrError::ConfigVersionMismatch { .. }), "got {err:?}");
}

#[test]
fn view_published_round_trips_and_only_true_or_false_is_accepted() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let view_id = db
        .with_lifecycle_tx(|tx| {
            let vid = datei_store_build::ir::db::find_view_id_by_name_in_conn(tx.conn(), "reading")?
                .expect("reading view exists");
            assert!(!view_config::resolve_published(tx.conn(), vid)?);
            view_config::set(tx, vid, &ViewConfigKey::ViewPublished, &true)?;
            Ok(vid)
        })
        .expect("write");

    let exported = export(&mut db);
    db.with_lifecycle_tx(|tx| view_config::delete(tx, view_id, &ViewConfigKey::ViewPublished))
        .expect("clear");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply");
    assert!(db
        .with_lifecycle_tx(|tx| view_config::resolve_published(tx.conn(), view_id))
        .expect("resolve"));

    let mut bad = exported;
    let entry = bad.views[0]
        .config
        .iter_mut()
        .find(|e| e.key == "view.published")
        .expect("published entry");
    entry.value = "yes".into();
    assert!(db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &bad))
        .is_err());
}

#[test]
fn published_views_are_listed_in_id_order() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let listed = db
        .with_lifecycle_tx(|tx| {
            let a = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "a", "A")?;
            let _b = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "b", "B")?;
            let c = datei_store_build::ir::db::ensure_view_with_name_in_conn(tx.conn(), "c", "C")?;
            view_config::set(tx, c, &ViewConfigKey::ViewPublished, &true)?;
            view_config::set(tx, a, &ViewConfigKey::ViewPublished, &true)?;
            datei_store_build::ir::db::published_views_in_conn(tx.conn())
        })
        .expect("list");
    let names: Vec<_> = listed.iter().map(|(_, n, l)| (n.as_str(), l.as_str())).collect();
    assert_eq!(names, [("a", "A"), ("c", "C")]);
}

// ===== Named artefacts: driving file and TOCs ===========================

fn doc_with_artefacts(db: &mut IrDb) -> ConfigDoc {
    seed_config(db);
    let mut doc = export(db);
    doc.views[0].config.retain(|e| e.key != "view.display_unit_kind");
    doc.views[0].config.push(ConfigEntryDoc {
        key: "view.display_unit_kind".into(),
        value: "file_driven".into(),
    });
    doc.views[0].driving_file = Some(LogicalPath::new("driving/main.xml").unwrap());
    doc.project.tocs = vec![
        TocDoc {
            name: "landing".into(),
            role: TocRole::Landing,
            path: LogicalPath::new("toc/landing.xml").unwrap(),
        },
        TocDoc {
            name: "side".into(),
            role: TocRole::Panel,
            path: LogicalPath::new("toc/side.xml").unwrap(),
        },
    ];
    doc
}

fn refusal(doc: &ConfigDoc) -> String {
    match config_doc::validate_definitions(doc) {
        Err(IrError::InvalidConfig(msg)) => msg,
        other => panic!("expected InvalidConfig, got {other:?}"),
    }
}

#[test]
fn driving_file_and_tocs_round_trip_through_toml() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let doc = doc_with_artefacts(&mut db);

    let text = toml::to_string(&doc).expect("serialise");
    assert!(text.contains("driving_file = \"driving/main.xml\""));
    assert!(text.contains("role = \"landing\"") && text.contains("role = \"panel\""));
    let parsed: ConfigDoc = toml::from_str(&text).expect("deserialise");
    assert_eq!(doc, parsed);
    config_doc::validate_definitions(&parsed).expect("valid");
    db.close().unwrap();
}

#[test]
fn a_bad_path_or_role_fails_at_parse() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let doc = doc_with_artefacts(&mut db);
    let text = toml::to_string(&doc).expect("serialise");

    let bad_path = text.replace("driving/main.xml", "../x.xml");
    let err = ConfigDoc::parse(&bad_path).unwrap_err();
    assert!(err.to_string().contains("../x.xml"), "{err}");
    let bad_role = text.replace("role = \"panel\"", "role = \"side\"");
    let err = ConfigDoc::parse(&bad_role).unwrap_err();
    assert!(err.to_string().contains("side"), "{err}");
    db.close().unwrap();
}

#[test]
fn toc_and_driving_file_rules_are_refused_naming_the_entry() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    let base = doc_with_artefacts(&mut db);

    let mut doc = base.clone();
    doc.project.tocs[1].name = "landing".into();
    assert!(refusal(&doc).contains("`landing`"));

    let mut doc = base.clone();
    doc.project.tocs[1].role = TocRole::Landing;
    let msg = refusal(&doc);
    assert!(msg.contains("`side`") && msg.contains("landing"));

    let mut doc = base.clone();
    doc.views[0].config.retain(|e| e.key != "view.display_unit_kind");
    let view_name = doc.views[0].name.clone();
    assert!(refusal(&doc).contains(&format!("`{view_name}`")));
    db.close().unwrap();
}

const DRIVING_FILE: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="w1" domains="#wA #wB">
      <link xml:id="w1.1" target="a.xml#p1 b.xml#p1"/>
    </linkGrp>
  </standOff>
</TEI>"##;

const PANEL_TOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><standOff>
  <list type="toc"><item corresp="driven#w1"/></list>
</standOff></TEI>"##;

/// A file-driven view with a loaded driving file and a loaded panel TOC.
fn load_artefacts(db: &mut IrDb) {
    use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
    let view = db.ensure_view("driven").expect("view");
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ViewDisplayUnitKind,
            &DisplayUnitKind::FileDriven.as_sql().to_string(),
        )?;
        datei_store_build::pipeline::load_driving_file(tx, view, "driving/d.xml", DRIVING_FILE)?;
        datei_store_build::ir::toc::load(
            tx.conn(),
            "books",
            datei_store_build::ir::toc::TocRole::Panel,
            "toc/books.xml",
            PANEL_TOC,
        )
    })
    .expect("load artefacts");
}

#[test]
fn loaded_driving_file_and_toc_are_exported_and_round_trip_through_toml() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    load_artefacts(&mut db);

    let doc = export(&mut db);
    assert_eq!(doc.views[0].driving_file, Some(LogicalPath::new("driving/d.xml").unwrap()));
    assert_eq!(
        doc.project.tocs,
        vec![TocDoc {
            name: "books".into(),
            role: TocRole::Panel,
            path: LogicalPath::new("toc/books.xml").unwrap(),
        }]
    );

    let text = toml::to_string(&doc).expect("serialise");
    let parsed: ConfigDoc = toml::from_str(&text).expect("parse");
    assert_eq!(parsed, doc);
    db.close().unwrap();
}

/// An apply drops the loaded artefacts, so the references the document
/// carries name nothing afterwards.
#[test]
fn an_apply_of_the_exported_references_leaves_nothing_loaded_to_export() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    load_artefacts(&mut db);

    let doc = export(&mut db);
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");

    let after = export(&mut db);
    assert!(after.project.tocs.is_empty());
    assert!(after.views.iter().all(|v| v.driving_file.is_none()));
    db.close().unwrap();
}

#[test]
fn an_empty_back_link_label_aborts_the_apply_naming_the_view() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    let view = doc.views[0].name.clone();
    doc.views[0].config.push(ConfigEntryDoc {
        key: "links.references".into(),
        value: r#"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩","label":""}}]"#.into(),
    });
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("must abort");
    let IrError::InvalidConfig(message) = err else {
        panic!("{err:?}");
    };
    assert!(message.contains(&format!("{view:?}")), "{message}");
    assert!(message.contains("back_link.label"), "{message}");
    db.close().unwrap();
}

#[test]
fn applying_a_style_row_with_an_invalid_state_prefix_is_refused() {
    use datei_store_build::ir::config_doc::EditedStyleDoc;
    use datei_store_build::ir::view_config::ViewConfigKey;
    use datei_store_build::prefix::TOGGLE_ATTR_PREFIX;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let good = export(&mut db);
    let view_name = good.views[0].name.clone();
    let mut doc = good.clone();
    doc.views[0].config.push(ConfigEntryDoc {
        key: ViewConfigKey::ViewToggles.to_dotted(),
        value: r#"[{"name":"notes","label":"Notes","options":[{"name":"on","label":"On"}]}]"#.to_string(),
    });
    let row = |selector: String| EditedStyleDoc {
        element: "hi".into(),
        selector,
        order_idx: 99,
        css_body: "font-style: italic;".into(),
        label_generator: None,
    };
    let attr = |state: &str| format!("[{TOGGLE_ATTR_PREFIX}notes=\"{state}\"]");

    let mut valid = doc.clone();
    valid.views[0].edited_styles.push(row(format!("{} tei-hi", attr("on"))));
    config_doc::validate_definitions(&valid).expect("a valid state prefix is accepted");

    for bad in [
        format!("{} tei-hi", attr("gone")),
        format!("[{TOGGLE_ATTR_PREFIX}other=\"on\"] tei-hi"),
        format!("tei-hi {}", attr("on")),
    ] {
        let mut with_bad = doc.clone();
        with_bad.views[0].edited_styles.push(row(bad.clone()));
        let err = db
            .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &with_bad))
            .expect_err(&bad)
            .to_string();
        assert!(
            err.contains(&view_name) && err.contains(&bad),
            "the error must name the view and selector: {err}"
        );
    }
    db.close().unwrap();
}

#[test]
fn a_view_filter_label_round_trips_through_the_document() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    doc.project.view_filter_label = Some("Korpus".into());
    let text = toml::to_string(&doc).expect("serialise");
    let parsed: ConfigDoc = toml::from_str(&text).expect("deserialise");
    assert_eq!(doc, parsed);

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &parsed))
        .expect("apply");
    assert_eq!(export(&mut db), doc);

    let mut padded = doc.clone();
    padded.project.view_filter_label = Some("  Korpus ".into());
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &padded))
        .expect("apply padded");
    assert_eq!(export(&mut db).project.view_filter_label.as_deref(), Some("Korpus"));
    db.close().unwrap();
}

#[test]
fn a_document_without_a_view_filter_label_clears_a_stored_one() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    assert_eq!(doc.project.view_filter_label, None);
    let text = toml::to_string(&doc).expect("serialise");
    assert!(!text.contains("view_filter_label"));

    db.with_lifecycle_tx(|tx| IrDb::set_view_filter_label_in_conn(tx.conn(), "Korpus"))
        .expect("store label");
    doc.project.view_filter_label = None;
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    assert_eq!(export(&mut db).project.view_filter_label, None);
    db.close().unwrap();
}

#[test]
fn a_blank_view_filter_label_or_one_a_dimension_takes_is_refused() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let doc = export(&mut db);

    let mut blank = doc.clone();
    blank.project.view_filter_label = Some("  ".into());
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &blank))
        .expect_err("blank label");
    assert!(err.to_string().contains("view_filter_label"), "{err}");

    let mut clash = doc.clone();
    clash.project.view_filter_label = Some("korpus".into());
    clash.project.search_dimensions = vec![serde_json::from_str(
        r#"{"id":"k","name":"Korpus","element":"div","label":{"attribute":"n"},"filter":true}"#,
    )
    .expect("dimension")];
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &clash))
        .expect_err("clashing dimension");
    assert!(err.to_string().contains("view_filter_label"), "{err}");
    db.close().unwrap();
}

/// A theme with every TOML value shape a theme uses: strings, an
/// integer, a float, an array and a multi-line string.
const THEME: &str = r##"
fonts = ["Junicode"]
home_url = "https://example.org/edition"
css = """
[data-datei-part~="menu"] [data-datei-part~="toc-heading"] {
    font-style: italic;
}
"""

[tokens]
primary = "#7a3b2e"
toc-heading-weight = 600
toc-indent = "12px"
scale = 1.25
"##;

#[test]
fn a_theme_round_trips_through_the_document_as_written() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let theme: toml::Table = toml::from_str(THEME).expect("theme");
    let mut doc = export(&mut db);
    doc.project.theme = Some(theme.clone());

    let text = toml::to_string(&doc).expect("serialise");
    let parsed: ConfigDoc = toml::from_str(&text).expect("deserialise");
    assert_eq!(parsed.project.theme.as_ref(), Some(&theme));
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &parsed))
        .expect("apply");

    let exported = export(&mut db);
    assert_eq!(exported.project.theme.as_ref(), Some(&theme));
    assert_eq!(exported, parsed);
    db.close().unwrap();
}

#[test]
fn a_document_without_a_theme_leaves_the_project_with_none() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let theme: toml::Table = toml::from_str(THEME).expect("theme");
    db.with_lifecycle_tx(|tx| IrDb::set_theme_toml_in_conn(tx.conn(), &theme))
        .expect("store theme");
    let mut doc = export(&mut db);
    assert_eq!(doc.project.theme.as_ref(), Some(&theme));

    doc.project.theme = None;
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    let stored = db
        .with_lifecycle_tx(|tx| IrDb::get_theme_toml_in_conn(tx.conn()))
        .expect("read theme");
    assert_eq!(stored, None);
    db.close().unwrap();
}

const REALISATIONS_TOML: &str = r#"
[[realisation]]
name = "spelling"
places = [ { element = "w", attribute = "norm" } ]
level = "norm"
[[realisation]]
name = "corrections"
places = [ { element = "choice", forms = ["sic", "corr"] } ]
level = "corr"
[[realisation]]
name = "abbreviations"
places = [ { element = "choice", forms = ["abbr", "expan"] } ]
search = { diplomatic = ["abbr", "expan"] }
[[realisation]]
name = "deletions"
places = [ { element = "del", optional = true } ]
level = "del"
"#;

fn declare_realisations(doc: &mut ConfigDoc, toml_text: &str) {
    let table: toml::Table = toml_text.parse().expect("parse toml");
    doc.project.realisation = table["realisation"].clone().try_into().expect("parse realisations");
}

#[test]
fn test_realisations_round_trip_through_apply_and_export() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    declare_realisations(&mut doc, REALISATIONS_TOML);

    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");

    let reexported = export(&mut db);
    assert_eq!(reexported.project.realisation, doc.project.realisation);
    assert_eq!(reexported, doc);
    let text = toml::to_string(&reexported).expect("serialise");
    let parsed: ConfigDoc = toml::from_str(&text).expect("deserialise");
    assert_eq!(parsed, doc);
    db.close().unwrap();
}

#[test]
fn test_realisations_with_a_repeated_name_are_refused() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    declare_realisations(
        &mut doc,
        r#"
[[realisation]]
name = "spelling"
places = [ { element = "w", attribute = "norm" } ]
[[realisation]]
name = "spelling"
places = [ { element = "del", optional = true } ]
"#,
    );

    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect_err("a repeated name is refused");
    assert!(matches!(err, IrError::RealisationInvalid(_)), "got {err:?}");
    db.close().unwrap();
}

const CLASHING_REALISATIONS_TOML: &str = r#"
[[realisation]]
name = "corrections"
places = [ { element = "choice", forms = ["sic", "corr"] } ]
[[realisation]]
name = "also-corrections"
places = [ { element = "choice", forms = ["sic", "corr"] } ]
"#;

#[test]
fn test_apply_config_reports_duplicate_place_and_diplomatic_levels() {
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    declare_realisations(&mut doc, CLASHING_REALISATIONS_TOML);

    let report = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply")
        .realisations;

    assert!(
        report.findings.iter().any(|f| matches!(
            f,
            datei_core::processing::realisation::RealisationFinding::DuplicatePlace { kept, dropped, .. }
                if kept.as_str() == "corrections" && dropped.as_str() == "also-corrections"
        )),
        "{:?}",
        report.findings
    );
    let corrections = report
        .diplomatic
        .iter()
        .find(|(name, _)| name.as_str() == "corrections")
        .expect("corrections listed");
    let levels: Vec<&str> = corrections.1.iter().map(|l| l.as_str()).collect();
    assert_eq!(levels, ["sic"]);
    db.close().unwrap();
}

#[test]
fn test_realisation_report_lists_toggle_overlap_and_levels_without_toggles_per_view() {
    use datei_core::processing::realisation::RealisationFinding;
    use datei_store_build::ir::view_config::ViewConfigKey;

    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    seed_config(&mut db);
    let mut doc = export(&mut db);
    declare_realisations(&mut doc, REALISATIONS_TOML);
    let toggles = r#"[
        {"name":"one","label":"One","default":"a","options":[
            {"name":"a","label":"A","levels":{"spelling":"norm"}},
            {"name":"b","label":"B"}]},
        {"name":"two","label":"Two","default":"a","options":[
            {"name":"a","label":"A","levels":{"spelling":"text"}},
            {"name":"b","label":"B"}]}]"#;
    doc.views[0].config.push(ConfigEntryDoc {
        key: ViewConfigKey::ViewToggles.to_dotted(),
        value: toggles.into(),
    });
    doc.views[0].config.push(ConfigEntryDoc {
        key: ViewConfigKey::ViewRealisation.to_dotted(),
        value: r#"{"deletions":{"level":"all"},"corrections":{"level":"sic"}}"#.into(),
    });

    let report = config_doc::realisation_report(&doc);

    assert!(
        report.findings.iter().any(|f| matches!(
            f,
            RealisationFinding::ToggleOverlap { view, realisation, toggles }
                if *view == doc.views[0].name
                    && realisation.as_str() == "spelling"
                    && toggles == &["one".to_string(), "two".to_string()]
        )),
        "{:?}",
        report.findings
    );
    let (_, levels) = report
        .levels_without_toggles
        .iter()
        .find(|(view, _)| *view == doc.views[0].name)
        .expect("view resolved");
    let level_of = |name: &str| {
        levels
            .iter()
            .find(|(r, _)| r.as_str() == name)
            .unwrap_or_else(|| panic!("{name} listed"))
            .1
            .as_ref()
            .map(|l| l.as_str().to_string())
    };
    assert_eq!(level_of("corrections").as_deref(), Some("sic"));
    assert_eq!(level_of("deletions"), None, "view all beats the project level");
    assert_eq!(
        level_of("spelling").as_deref(),
        Some("norm"),
        "the toggles' bindings do not reach it"
    );
    db.close().unwrap();
}
