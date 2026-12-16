//! The writes of `ir/view_config`; its reads are `datei_store`'s.

pub use datei_store::ir::view_config::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::types::ViewId;
use super::LifecycleTx;

/// Write one typed value.
///
/// If `value.is_default()` is true, the row is DELETEd instead of
/// upserted. Validates element-name
/// segments in `key` via [`validate_element_name`] before writing.
///
/// Bumps `views.cache_generation` on any actual change (insert,
/// update, or delete-of-existing). A default-write that targeted an
/// already-absent row leaves `cache_generation` untouched, preserving
/// idempotency for cache-aware readers.
pub fn set<T: ToConfigValue>(
    tx: &mut LifecycleTx<'_>,
    view_id: ViewId,
    key: &ViewConfigKey,
    value: &T,
) -> Result<(), IrError> {
    validate_key_segments(key)?;
    let dotted = key.to_dotted();
    if value.is_default() {
        let n = tx.conn_mut().execute(
            "DELETE FROM view_config WHERE view_id = ?1 AND key = ?2",
            params![view_id.0, dotted],
        )?;
        if n > 0 {
            bump_cache_generation(tx, view_id)?;
        }
        return Ok(());
    }
    let encoded = value.to_config_value();
    match key {
        ViewConfigKey::SearchResultSets => {
            parse_search_result_sets(tx.conn(), view_id, &encoded)?;
        }
        ViewConfigKey::SearchUnitListing => {
            parse_search_unit_listing(tx.conn(), view_id, &encoded)?;
        }
        ViewConfigKey::SearchScopedFilters => {
            parse_search_scoped_filters(tx.conn(), view_id, &encoded)?;
        }
        ViewConfigKey::WhitespaceRules => {
            parse_whitespace_rules(tx.conn(), view_id, &encoded)?;
        }
        ViewConfigKey::TextFromAttribute => {
            parse_text_from_attribute_syntax(&view_name(tx.conn(), view_id)?, &encoded)?;
        }
        ViewConfigKey::LinksEntities => {
            parse_entity_link_elements_syntax(&view_name(tx.conn(), view_id)?, &encoded)?;
        }
        ViewConfigKey::ViewPopoverSlots => {
            parse_popover_slots(&view_name(tx.conn(), view_id)?, &encoded)?;
        }
        ViewConfigKey::ViewImageViewers => {
            let project = super::image_viewer::project_options(tx.conn())?;
            super::image_viewer::validate_image_viewers(&view_name(tx.conn(), view_id)?, &encoded, &project)?;
        }
        ViewConfigKey::ViewToggles => {
            let view = view_name(tx.conn(), view_id)?;
            let toggles = parse_toggles(&view, &encoded)?;
            let declared = datei_store::ir::db::IrDb::get_realisations_in_conn(tx.conn())?;
            check_realisation_bindings(&view, &declared, &toggles, &Default::default())?;
        }
        ViewConfigKey::ViewRealisation => {
            let view = view_name(tx.conn(), view_id)?;
            let settings = parse_view_realisations(&view, &encoded)?;
            let declared = datei_store::ir::db::IrDb::get_realisations_in_conn(tx.conn())?;
            check_realisation_bindings(&view, &declared, &[], &settings)?;
        }
        ViewConfigKey::LinksReferences => {
            parse_reference_rows_syntax(&view_name(tx.conn(), view_id)?, &encoded)?;
        }
        ViewConfigKey::FinderFields => {
            super::fields::parse_fields_syntax(&view_name(tx.conn(), view_id)?, &encoded)?;
        }
        ViewConfigKey::FinderPageSize => {
            parse_finder_page_size(&view_name(tx.conn(), view_id)?, &encoded)?;
        }
        ViewConfigKey::FinderUnavailable => {
            parse_finder_unavailable(&view_name(tx.conn(), view_id)?, &encoded)?;
        }
        ViewConfigKey::FinderLayout => {
            parse_finder_layout(&view_name(tx.conn(), view_id)?, &encoded)?;
        }
        ViewConfigKey::ViewUnitNav => {
            parse_unit_nav(&view_name(tx.conn(), view_id)?, &encoded)?;
        }
        ViewConfigKey::ViewColumnControlCss => {
            crate::processing::css_root_url::ensure_none(&encoded)?;
        }
        _ => {}
    }
    tx.conn_mut().execute(
        "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3) \
         ON CONFLICT (view_id, key) DO UPDATE SET value = excluded.value",
        params![view_id.0, dotted, encoded],
    )?;
    bump_cache_generation(tx, view_id)?;
    Ok(())
}

/// Delete one row (no-op if absent).
///
/// Bumps `views.cache_generation` only when a row was actually
/// deleted (idempotency contract: repeated deletes do not invalidate
/// downstream caches).
pub fn delete(tx: &mut LifecycleTx<'_>, view_id: ViewId, key: &ViewConfigKey) -> Result<(), IrError> {
    validate_key_segments(key)?;
    let dotted = key.to_dotted();
    let n = tx.conn_mut().execute(
        "DELETE FROM view_config WHERE view_id = ?1 AND key = ?2",
        params![view_id.0, dotted],
    )?;
    if n > 0 {
        bump_cache_generation(tx, view_id)?;
    }
    Ok(())
}

/// Increment `views.cache_generation` for the given view. Called by
/// `set` / `delete` on any actual mutation so cache-aware readers
/// (preview iframe, route map) can detect a stale snapshot.
fn bump_cache_generation(tx: &mut LifecycleTx<'_>, view_id: ViewId) -> Result<(), IrError> {
    tx.conn_mut().execute(
        "UPDATE views SET cache_generation = cache_generation + 1 WHERE id = ?1",
        params![view_id.0],
    )?;
    Ok(())
}

/// Write a freshly inserted view's kind and chunking: `file_based`,
/// divided per file. Every `views` insert calls this, so a view never
/// exists without the two rows; creation and restore overwrite them.
/// A raw insert, because it runs on the connection that inserted the
/// row, not through a [`LifecycleTx`].
pub(crate) fn write_new_view_defaults_in_conn(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    let mut stmt = conn.prepare_cached("INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3)")?;
    stmt.execute(params![
        view_id.0,
        ViewConfigKey::ViewDisplayUnitKind.to_dotted(),
        DisplayUnitKind::FileBased.as_sql()
    ])?;
    stmt.execute(params![
        view_id.0,
        ViewConfigKey::ViewChunking.to_dotted(),
        Chunking::Split.as_sql()
    ])?;
    Ok(())
}

// ---------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::config::{AttrMode, ChunkSortPreset, Direction, LabelGenerator, LabelPart, SortKey, Target};
    use crate::ir::types::{SourceFileId, ViewId};

    #[test]
    fn element_name_accepts_lowercase_dash_digits() {
        assert!(validate_element_name("head").is_ok());
        assert!(validate_element_name("pers-name").is_ok());
        assert!(validate_element_name("div2").is_ok());
    }

    #[test]
    fn element_name_rejects_uppercase_nonascii_punct() {
        assert!(matches!(
            validate_element_name("HEAD"),
            Err(ParseKeyError::InvalidElementName(_))
        ));
        assert!(matches!(
            validate_element_name("Hēad"),
            Err(ParseKeyError::InvalidElementName(_))
        ));
        assert!(matches!(
            validate_element_name("head!"),
            Err(ParseKeyError::InvalidElementName(_))
        ));
        assert!(matches!(
            validate_element_name("1head"),
            Err(ParseKeyError::InvalidElementName(_))
        ));
        assert!(matches!(validate_element_name(""), Err(ParseKeyError::InvalidElementName(_))));
        let too_long = "a".repeat(65);
        assert!(matches!(
            validate_element_name(&too_long),
            Err(ParseKeyError::InvalidElementName(_))
        ));
    }

    #[test]
    fn to_dotted_round_trips_for_all_variants() {
        let cases = vec![
            ViewConfigKey::CssBaseStylesheet,
            ViewConfigKey::GranularityPreambleAsSeparateChunk,
            ViewConfigKey::SplitConfigMode { source_file_id: SourceFileId(1) },
            ViewConfigKey::SplitConfigSplitElement { source_file_id: SourceFileId(42) },
            ViewConfigKey::SplitConfigSplitPath { source_file_id: SourceFileId(999) },
            ViewConfigKey::SplitConfigSplitElementAttributes { source_file_id: SourceFileId(7) },
            ViewConfigKey::BehaviourField { element: "persname".into(), field: "display".into() },
            ViewConfigKey::ChoiceField { field: "preferred".into() },
            ViewConfigKey::FontField { field: "family".into() },
            ViewConfigKey::ElementScalar { name: "head".into(), field: "display".into() },
            ViewConfigKey::ViewLabelGenerator,
            ViewConfigKey::ViewColumnHeadingGenerator,
            ViewConfigKey::ViewChunkSortPreset,
            ViewConfigKey::MilestonePropMode { kind: "pb".into() },
            ViewConfigKey::MilestonePropAttrs { kind: "handshift".into() },
            ViewConfigKey::MilestonePropCarryIn { kind: "milestone-chapter".into() },
            ViewConfigKey::ViewDisplayUnitKind,
            ViewConfigKey::ViewChunking,
            ViewConfigKey::ViewColumnAxis,
            ViewConfigKey::ViewColumnControlLabel,
            ViewConfigKey::ViewColumnControlCss,
            ViewConfigKey::ViewUnitSelectLabel,
            ViewConfigKey::ViewUnitNav,
            ViewConfigKey::ViewHeading,
            ViewConfigKey::ViewPageWidth,
            ViewConfigKey::ViewPublished,
            ViewConfigKey::ViewPopoverSlots,
            ViewConfigKey::ViewImageViewers,
            ViewConfigKey::ViewToggles,
            ViewConfigKey::ViewRealisation,
            ViewConfigKey::ContainerElement,
            ViewConfigKey::ContainerFilterJson,
            ViewConfigKey::SearchExclude,
            ViewConfigKey::SearchSegmentElements,
            ViewConfigKey::SearchResultSets,
            ViewConfigKey::SearchUnitListing,
            ViewConfigKey::SearchScopedLabel,
            ViewConfigKey::SearchScopedResultName,
            ViewConfigKey::SearchScopedFilters,
            ViewConfigKey::WhitespaceRules,
            ViewConfigKey::TextFromAttribute,
            ViewConfigKey::LinksEntities,
            ViewConfigKey::LinksReferences,
            ViewConfigKey::FinderLabel,
            ViewConfigKey::FinderPageSize,
            ViewConfigKey::FinderUnavailable,
            ViewConfigKey::FinderLayout,
            ViewConfigKey::FinderFreeText,
            ViewConfigKey::FinderViewOrderLabel,
            ViewConfigKey::FinderCountLabel,
            ViewConfigKey::FinderFields,
            ViewConfigKey::PanelTable,
            ViewConfigKey::PanelLabel,
            ViewConfigKey::PanelFilterLabel,
        ];
        for c in cases {
            let s = c.to_dotted();
            let parsed = ViewConfigKey::parse(&s).expect("round-trip parse");
            assert_eq!(parsed, c, "round-trip failed for {s}");
        }
    }

    #[test]
    fn parse_invalid_element_name_rejected() {
        let err = ViewConfigKey::parse("elements.HEAD.display").unwrap_err();
        assert!(matches!(err, ParseKeyError::InvalidElementName(_)));
    }

    #[test]
    fn parse_unknown_prefix_rejected() {
        let err = ViewConfigKey::parse("futurekey.foo.bar").unwrap_err();
        assert!(matches!(err, ParseKeyError::UnknownPrefix(_)));
    }

    #[test]
    fn parse_unknown_leaf_rejected() {
        let err = ViewConfigKey::parse("css.unknown_field").unwrap_err();
        assert!(matches!(err, ParseKeyError::UnknownLeaf(_)));
    }

    #[test]
    fn is_json_at_leaf_covers_json_variants() {
        assert!(ViewConfigKey::ViewLabelGenerator.is_json_at_leaf());
        assert!(ViewConfigKey::ViewColumnHeadingGenerator.is_json_at_leaf());
        assert!(ViewConfigKey::ViewChunkSortPreset.is_json_at_leaf());
        assert!(ViewConfigKey::MilestonePropAttrs { kind: "pb".into() }.is_json_at_leaf());
        assert!(ViewConfigKey::ContainerFilterJson.is_json_at_leaf());
        assert!(ViewConfigKey::SearchSegmentElements.is_json_at_leaf());
        assert!(ViewConfigKey::SearchResultSets.is_json_at_leaf());
        assert!(ViewConfigKey::ViewPopoverSlots.is_json_at_leaf());
        assert!(ViewConfigKey::ViewImageViewers.is_json_at_leaf());
        assert!(ViewConfigKey::ViewToggles.is_json_at_leaf());
        assert!(ViewConfigKey::ViewRealisation.is_json_at_leaf());
        assert!(ViewConfigKey::SearchUnitListing.is_json_at_leaf());
        assert!(ViewConfigKey::WhitespaceRules.is_json_at_leaf());
        assert!(ViewConfigKey::TextFromAttribute.is_json_at_leaf());
        assert!(ViewConfigKey::LinksReferences.is_json_at_leaf());
        assert!(ViewConfigKey::FinderFields.is_json_at_leaf());
        assert!(!ViewConfigKey::FinderLabel.is_json_at_leaf());
        assert!(!ViewConfigKey::PanelTable.is_json_at_leaf());
        assert!(!ViewConfigKey::PanelLabel.is_json_at_leaf());
        assert!(!ViewConfigKey::PanelFilterLabel.is_json_at_leaf());
        assert!(!ViewConfigKey::FinderPageSize.is_json_at_leaf());
        assert!(!ViewConfigKey::FinderUnavailable.is_json_at_leaf());
        assert!(!ViewConfigKey::FinderLayout.is_json_at_leaf());
        assert!(!ViewConfigKey::FinderFreeText.is_json_at_leaf());
        assert!(ViewConfigKey::SearchScopedFilters.is_json_at_leaf());
        assert!(!ViewConfigKey::SearchScopedLabel.is_json_at_leaf());
        assert!(!ViewConfigKey::SearchExclude.is_json_at_leaf());
        assert!(!ViewConfigKey::CssBaseStylesheet.is_json_at_leaf());
        assert!(!ViewConfigKey::ContainerElement.is_json_at_leaf());
        assert!(!ViewConfigKey::ViewDisplayUnitKind.is_json_at_leaf());
        assert!(!ViewConfigKey::ViewColumnAxis.is_json_at_leaf());
        assert!(!ViewConfigKey::ViewColumnControlLabel.is_json_at_leaf());
        assert!(!ViewConfigKey::ViewColumnControlCss.is_json_at_leaf());
        assert!(!ViewConfigKey::MilestonePropCarryIn { kind: "pb".into() }.is_json_at_leaf());
        assert!(!ViewConfigKey::ElementScalar { name: "head".into(), field: "display".into() }.is_json_at_leaf());
        assert!(ViewConfigKey::ElementScalar { name: "pb".into(), field: "iiif_image".into() }.is_json_at_leaf());
    }

    fn search_conn() -> Connection {
        let mut conn = Connection::open_in_memory().expect("open in-memory");
        crate::ir::schema::init_schema(&mut conn).expect("init schema");
        conn.execute_batch("INSERT INTO views (id, name, label) VALUES (1, 'v', 'V');")
            .expect("seed view");
        conn
    }

    #[test]
    fn resolve_finder_reads_free_text_and_the_view_order_label() {
        let conn = search_conn();
        let put = |k: &str, v: &str| {
            conn.execute(
                "INSERT OR REPLACE INTO view_config (view_id, key, value) VALUES (1, ?1, ?2)",
                rusqlite::params![k, v],
            )
            .expect("write");
        };
        put("finder.label", "Finden");
        put("finder.page_size", "10");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.free_text, None);
        put("finder.free_text", "  \t");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.free_text, None);
        put("finder.free_text", "Freitext");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.free_text.as_deref(), Some("Freitext"));
        assert_eq!(finder.view_order_label, DEFAULT_VIEW_ORDER_LABEL);
        put("finder.view_order_label", "Korpus");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.view_order_label, "Korpus");
    }

    #[test]
    fn resolve_finder_reads_the_count_label() {
        let conn = search_conn();
        let put = |k: &str, v: &str| {
            conn.execute(
                "INSERT OR REPLACE INTO view_config (view_id, key, value) VALUES (1, ?1, ?2)",
                rusqlite::params![k, v],
            )
            .expect("write");
        };
        put("finder.label", "Finden");
        put("finder.page_size", "10");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.count_label, None);
        put("finder.count_label", "  \t");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.count_label, None);
        put("finder.count_label", "Briefe");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.count_label.as_deref(), Some("Briefe"));
    }

    #[test]
    fn resolve_finder_reads_unavailable() {
        let conn = search_conn();
        let put = |k: &str, v: &str| {
            conn.execute(
                "INSERT INTO view_config (view_id, key, value) VALUES (1, ?1, ?2)",
                rusqlite::params![k, v],
            )
            .expect("write");
        };
        put("finder.label", "Finden");
        put("finder.page_size", "10");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.unavailable, Unavailable::Disable);
        put("finder.unavailable", "hide");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.unavailable, Unavailable::Hide);
    }

    #[test]
    fn resolve_finder_reads_layout() {
        let conn = search_conn();
        let put = |k: &str, v: &str| {
            conn.execute(
                "INSERT INTO view_config (view_id, key, value) VALUES (1, ?1, ?2)",
                rusqlite::params![k, v],
            )
            .expect("write");
        };
        put("finder.label", "Finden");
        put("finder.page_size", "10");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.layout, FinderLayout::Columns);
        put("finder.layout", "stacked");
        let finder = resolve_finder(&conn, ViewId(1)).unwrap().expect("finder");
        assert_eq!(finder.layout, FinderLayout::Stacked);
    }

    #[test]
    fn search_keys_default_when_absent() {
        let conn = search_conn();
        assert!(!resolve_search_excluded(&conn, ViewId(1)).unwrap());
        assert_eq!(
            resolve_search_segment_elements(&conn, ViewId(1)).unwrap(),
            ["p", "l", "ab", "head", "item", "cell"]
        );
    }

    #[test]
    fn display_unit_kind_sql_round_trip() {
        assert_eq!(DisplayUnitKind::FileBased.as_sql(), "file_based");
        assert_eq!(DisplayUnitKind::FileDriven.as_sql(), "file_driven");
        for k in [DisplayUnitKind::FileBased, DisplayUnitKind::FileDriven] {
            assert_eq!(DisplayUnitKind::from_sql(k.as_sql()).unwrap(), k);
        }
        // A present-but-unrecognised value is an error, never a guess.
        assert!(matches!(
            DisplayUnitKind::from_sql("garbage"),
            Err(crate::ir::CoreError::InvalidConfig(_))
        ));
    }

    #[test]
    fn resolve_display_unit_kind_defaults_to_file_based_when_absent() {
        let mut conn = Connection::open_in_memory().expect("open in-memory");
        crate::ir::schema::init_schema(&mut conn).expect("init schema");
        conn.execute_batch("INSERT INTO views (id, name, label) VALUES (1, 'v', 'V');")
            .expect("seed view");

        // No row written: every view predating the key is file-based,
        // so absence resolves to `FileBased` rather than erroring.
        assert_eq!(
            resolve_display_unit_kind(&conn, ViewId(1)).expect("resolve"),
            DisplayUnitKind::FileBased
        );
    }

    #[test]
    fn resolve_display_unit_kind_reads_a_written_row() {
        let mut conn = Connection::open_in_memory().expect("open in-memory");
        crate::ir::schema::init_schema(&mut conn).expect("init schema");
        conn.execute_batch("INSERT INTO views (id, name, label) VALUES (1, 'v', 'V');")
            .expect("seed view");
        conn.execute(
            "INSERT INTO view_config (view_id, key, value) VALUES (1, ?1, ?2)",
            rusqlite::params![
                ViewConfigKey::ViewDisplayUnitKind.to_dotted(),
                DisplayUnitKind::FileDriven.as_sql()
            ],
        )
        .expect("write kind");

        assert_eq!(
            resolve_display_unit_kind(&conn, ViewId(1)).expect("resolve"),
            DisplayUnitKind::FileDriven
        );
    }

    #[test]
    fn bool_round_trip_and_default() {
        assert!(<bool as ToConfigValue>::is_default(&false));
        assert!(!<bool as ToConfigValue>::is_default(&true));
        assert_eq!(true.to_config_value(), "true");
        assert_eq!(false.to_config_value(), "false");
        assert!(bool::from_config_value("true").unwrap());
        assert!(!bool::from_config_value("false").unwrap());
        assert!(bool::from_config_value("yes").is_err());
    }

    #[test]
    fn option_string_round_trip() {
        let none: Option<String> = None;
        assert!(none.is_default());
        let some = Some("hello".to_string());
        assert!(!some.is_default());
        assert_eq!(some.to_config_value(), "hello");
        assert_eq!(<Option<String> as FromConfigValue>::from_config_value("").unwrap(), None);
        assert_eq!(
            <Option<String> as FromConfigValue>::from_config_value("hello").unwrap(),
            Some("hello".into())
        );
    }

    #[test]
    fn label_generator_json_round_trip() {
        let lg = LabelGenerator {
            parts: vec![
                LabelPart::Text { value: "Letter ".into() },
                LabelPart::AttributeRef {
                    target: Target::InScope,
                    attribute: "n".into(),
                    mode: AttrMode::Value,
                    regex: None,
                },
            ],
            ..Default::default()
        };
        assert!(!lg.is_default());
        let encoded = lg.to_config_value();
        let decoded: LabelGenerator = LabelGenerator::from_config_value(&encoded).unwrap();
        assert_eq!(decoded.parts.len(), 2);

        let empty = LabelGenerator::default();
        assert!(empty.is_default());
    }

    #[test]
    fn chunk_sort_preset_json_round_trip() {
        let preset = ChunkSortPreset {
            keys: vec![
                SortKey::AttributeRef {
                    target: Target::InScope,
                    attribute: "n".into(),
                    mode: Default::default(),
                    regex: None,
                    direction: Direction::Asc,
                },
                SortKey::ElementText {
                    target: Target::InScope,
                    regex: None,
                    direction: Direction::Desc,
                },
            ],
        };
        assert!(!preset.is_default());
        let encoded = preset.to_config_value();
        // Wire shape: tagged-enum discriminator + `direction` as bare
        // "asc"/"desc" (unit enum, snake_case). Explicit checks keep
        // the wire shape asserted so a future rename breaks this test.
        assert!(encoded.contains("\"type\":\"attribute_ref\""));
        assert!(encoded.contains("\"type\":\"element_text\""));
        assert!(encoded.contains("\"direction\":\"asc\""));
        assert!(encoded.contains("\"direction\":\"desc\""));

        let decoded: ChunkSortPreset = ChunkSortPreset::from_config_value(&encoded).unwrap();
        assert_eq!(decoded, preset);

        let empty = ChunkSortPreset::default();
        assert!(empty.is_default());
        // Direction defaults to Asc if omitted on the wire.
        let decoded_missing_dir: SortKey =
            serde_json::from_str(r#"{"type":"attribute_ref","target":{"type":"in_scope"},"attribute":"n"}"#)
                .expect("SortKey deserialises without explicit direction");
        assert_eq!(decoded_missing_dir.direction(), Direction::Asc);
    }

    #[test]
    fn vec_string_json_round_trip_and_default() {
        let v: Vec<String> = vec!["bold".into(), "italic".into()];
        assert_eq!(v.to_config_value(), "[\"bold\",\"italic\"]");
        let parsed: Vec<String> = Vec::<String>::from_config_value(&v.to_config_value()).unwrap();
        assert_eq!(parsed, v);

        let empty: Vec<String> = vec![];
        assert!(empty.is_default());
    }
}
