//! The writes of `ir/view_edited_styles`; its reads are `datei_store`'s.

pub use datei_store::ir::view_edited_styles::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::types::ViewId;
use crate::config::LabelGenerator;

// ---------------------------------------------------------------
// Mutators
// ---------------------------------------------------------------

/// Append a new variant card to `(view_id, element)`. Returns the
/// new row's `id`. Caller is responsible for computing `order_idx`
/// (typically via [`max_order_for_element`] `+ 1`).
///
/// The card carries `css_body` (may be empty) and an optional
/// `label_generator`. Both fields are independent — a card can style
/// only, inject a label only, or do both.
///
/// Note: when `label_generator` is `Some`, `selector` must be from
/// the bounded matcher subset (bare element, attribute-present,
/// attribute-equals, marker-class chains). This module does NOT
/// validate the selector shape — the value-variant matcher owns that
/// validation before it reaches storage.
pub fn insert(
    conn: &Connection,
    view_id: ViewId,
    element: &str,
    selector: &str,
    order_idx: i64,
    css_body: &str,
    label_generator: Option<&LabelGenerator>,
) -> Result<i64, IrError> {
    crate::processing::css_root_url::ensure_none(css_body)?;
    let lg_json = match label_generator {
        Some(lg) => Some(serde_json::to_string(lg)?),
        None => None,
    };
    conn.execute(
        "INSERT INTO view_edited_styles
            (view_id, element, selector, order_idx, css_body, label_generator)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![view_id.0, element, selector, order_idx, css_body, lg_json],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Replace the `css_body` of an existing card. Selector, element, and
/// label_generator are not touched — see [`update_label_generator`]
/// for that.
pub fn update_body(conn: &Connection, id: i64, css_body: &str) -> Result<(), IrError> {
    crate::processing::css_root_url::ensure_none(css_body)?;
    let n = conn.execute(
        "UPDATE view_edited_styles SET css_body = ?1 WHERE id = ?2",
        params![css_body, id],
    )?;
    if n == 0 {
        return Err(IrError::NotFound(format!("view_edited_styles id={id} (update_body)")));
    }
    Ok(())
}

/// Replace the `selector` of an existing card. Element, css_body,
/// and label_generator are not touched. Used by the plain-edit
/// raw-CSS editor on the Elements tab, which lets the user rewrite
/// both selector and body of a single rule as free text.
///
/// The selector string is stored verbatim — the caller is
/// responsible for grammar validation (via
/// `add_variant_selector_is_valid`) and, when the row carries a
/// `label_generator`, for the bounded-matcher parse check.
pub fn update_selector(conn: &Connection, id: i64, selector: &str) -> Result<(), IrError> {
    let n = conn.execute(
        "UPDATE view_edited_styles SET selector = ?1 WHERE id = ?2",
        params![selector, id],
    )?;
    if n == 0 {
        return Err(IrError::NotFound(format!("view_edited_styles id={id} (update_selector)")));
    }
    Ok(())
}

/// Replace the optional [`LabelGenerator`] on an existing card. Pass
/// `None` to clear it (turning a label-injecting card into a
/// styling-only card).
pub fn update_label_generator(
    conn: &Connection,
    id: i64,
    label_generator: Option<&LabelGenerator>,
) -> Result<(), IrError> {
    let lg_json = match label_generator {
        Some(lg) => Some(serde_json::to_string(lg)?),
        None => None,
    };
    let n = conn.execute(
        "UPDATE view_edited_styles SET label_generator = ?1 WHERE id = ?2",
        params![lg_json, id],
    )?;
    if n == 0 {
        return Err(IrError::NotFound(format!(
            "view_edited_styles id={id} (update_label_generator)"
        )));
    }
    Ok(())
}

/// Delete a single card by `id`. No-op if the row is already gone.
pub fn delete(conn: &Connection, id: i64) -> Result<(), IrError> {
    conn.execute("DELETE FROM view_edited_styles WHERE id = ?1", params![id])?;
    Ok(())
}

/// Delete every card for a view. Used by the "reset to defaults"
/// flow on the Elements tab — the next composer run will fall back
/// to structural defaults only.
pub fn delete_all_for_view(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    conn.execute("DELETE FROM view_edited_styles WHERE view_id = ?1", params![view_id.0])?;
    Ok(())
}

/// Swap the `order_idx` of two cards. Used to move a card up/down
/// in its group. The caller is responsible for ensuring both ids
/// belong to the same `(view_id, element)` group.
///
/// Implementation note: SQLite has no native swap, and a naive
/// two-step UPDATE would briefly violate any future uniqueness
/// constraint on `(view_id, element, order_idx)`. We use a
/// three-step temporary-value swap to keep the migration path open.
pub fn swap_order(conn: &Connection, id_a: i64, id_b: i64) -> Result<(), IrError> {
    if id_a == id_b {
        return Ok(());
    }
    // Read both `order_idx` values up-front.
    let order_a: i64 =
        conn.query_row("SELECT order_idx FROM view_edited_styles WHERE id = ?1", params![id_a], |r| {
            r.get(0)
        })?;
    let order_b: i64 =
        conn.query_row("SELECT order_idx FROM view_edited_styles WHERE id = ?1", params![id_b], |r| {
            r.get(0)
        })?;
    // Park id_a at a sentinel that cannot collide with any real row
    // (negative orders are not produced by [`insert`]).
    conn.execute(
        "UPDATE view_edited_styles SET order_idx = ?1 WHERE id = ?2",
        params![i64::MIN, id_a],
    )?;
    conn.execute(
        "UPDATE view_edited_styles SET order_idx = ?1 WHERE id = ?2",
        params![order_a, id_b],
    )?;
    conn.execute(
        "UPDATE view_edited_styles SET order_idx = ?1 WHERE id = ?2",
        params![order_b, id_a],
    )?;
    Ok(())
}

/// Update many card bodies in a single call. The handler uses this
/// for the "Save Elements tab" bulk operation: it collects edited
/// textareas and pushes the whole set at once. Updates run inside
/// an explicit SAVEPOINT so a single bad row aborts the batch and
/// leaves the table untouched.
///
/// Note: the signature is `&[(i64, String)]` for the prototype. If
/// it grows additional fields (e.g. selector edits) it should be
/// promoted to a dedicated `BodyUpdate` struct.
pub fn bulk_update_bodies(conn: &Connection, updates: &[(i64, String)]) -> Result<(), IrError> {
    if updates.is_empty() {
        return Ok(());
    }
    for (_, body) in updates {
        crate::processing::css_root_url::ensure_none(body)?;
    }
    conn.execute_batch("SAVEPOINT view_edited_styles_bulk")?;
    let result = (|| -> Result<(), IrError> {
        let mut stmt = conn.prepare("UPDATE view_edited_styles SET css_body = ?1 WHERE id = ?2")?;
        for (id, body) in updates {
            let n = stmt.execute(params![body, id])?;
            if n == 0 {
                return Err(IrError::NotFound(format!("view_edited_styles id={id} (bulk_update_bodies)")));
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            conn.execute_batch("RELEASE view_edited_styles_bulk")?;
            Ok(())
        }
        Err(e) => {
            // Best-effort rollback; surface the original error.
            let _ = conn.execute_batch("ROLLBACK TO view_edited_styles_bulk");
            let _ = conn.execute_batch("RELEASE view_edited_styles_bulk");
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::writes::*;
    use crate::ir::IrDb;

    fn open_db_with_view(slug: &str) -> (IrDb, ViewId) {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let mut db = IrDb::open(tmp.path()).unwrap();
        let view_id = db.ensure_view(slug).unwrap();
        std::mem::forget(tmp); // keep the tmp file alive for the db
        (db, view_id)
    }

    #[test]
    fn css_body_declares_display_none_recognises_canonical_and_customised() {
        assert!(css_body_declares_display_none("display: none;"));
        assert!(css_body_declares_display_none("display:none"));
        assert!(css_body_declares_display_none("DISPLAY: NONE"));
        assert!(css_body_declares_display_none("display: none; color: red;"));
        assert!(css_body_declares_display_none("color: red; display: none;"));

        assert!(!css_body_declares_display_none("display: block;"));
        assert!(!css_body_declares_display_none("visibility: hidden;"));
        assert!(!css_body_declares_display_none(""));
        assert!(!css_body_declares_display_none("color: red;"));
    }

    #[test]
    fn element_is_hidden_true_for_exact_display_none_row() {
        let (mut db, view_id) = open_db_with_view("v-hidden-true");
        db.with_lifecycle_tx(|tx| insert(tx.conn(), view_id, "teiheader", "tei-teiheader", 0, "display: none;", None))
            .unwrap();

        let hidden = db
            .with_lifecycle_tx(|tx| element_is_hidden(tx.conn(), view_id, "teiheader"))
            .unwrap();
        assert!(hidden, "exact tei-teiheader display:none row must count as hidden");
    }

    #[test]
    fn element_is_hidden_false_for_scoped_rule() {
        let (mut db, view_id) = open_db_with_view("v-hidden-scoped");
        db.with_lifecycle_tx(|tx| {
            // A predicate-scoped rule hides one variant of `<note>`
            // (footnotes) but does not hide the element as a whole.
            insert(
                tx.conn(),
                view_id,
                "note",
                "tei-note[data-place=\"foot\"]",
                0,
                "display: none;",
                None,
            )
        })
        .unwrap();

        let hidden = db
            .with_lifecycle_tx(|tx| element_is_hidden(tx.conn(), view_id, "note"))
            .unwrap();
        assert!(
            !hidden,
            "scoped `tei-note[data-place=\"foot\"]` rule must not count as hiding <note>"
        );
    }

    #[test]
    fn element_is_hidden_false_when_no_rows() {
        let (mut db, view_id) = open_db_with_view("v-hidden-empty");
        let hidden = db.with_lifecycle_tx(|tx| element_is_hidden(tx.conn(), view_id, "p")).unwrap();
        assert!(!hidden);
    }

    #[test]
    fn element_is_hidden_true_when_body_has_extra_declarations() {
        let (mut db, view_id) = open_db_with_view("v-hidden-customised");
        db.with_lifecycle_tx(|tx| {
            insert(
                tx.conn(),
                view_id,
                "teiheader",
                "tei-teiheader",
                0,
                "display: none; color: red;",
                None,
            )
        })
        .unwrap();

        let hidden = db
            .with_lifecycle_tx(|tx| element_is_hidden(tx.conn(), view_id, "teiheader"))
            .unwrap();
        assert!(hidden, "customised body containing display:none still counts as hidden");
    }

    // ---------------------------------------------------------------
    // unified variant model (css + optional label generator)
    // ---------------------------------------------------------------

    use crate::config::{AttrMode, LabelGenerator, LabelPart, Target};

    /// A small label generator with a single AttributeRef on the in-
    /// scope node, sufficient for round-trip coverage.
    fn sample_label_generator() -> LabelGenerator {
        LabelGenerator {
            parts: vec![
                LabelPart::Text { value: "no.".to_string() },
                LabelPart::AttributeRef {
                    target: Target::InScope,
                    attribute: "n".to_string(),
                    mode: AttrMode::Value,
                    regex: None,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn insert_styling_only_row_has_null_label_generator() {
        let (mut db, view_id) = open_db_with_view("v-v16-style-only");
        let id = db
            .with_lifecycle_tx(|tx| insert(tx.conn(), view_id, "p", "tei-p", 0, "margin: 0;", None))
            .unwrap();

        let rows = db.with_lifecycle_tx(|tx| list_for_element(tx.conn(), view_id, "p")).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.id, id);
        assert_eq!(row.css_body, "margin: 0;");
        assert!(row.label_generator.is_none());
    }

    #[test]
    fn insert_label_injecting_row_round_trips_generator() {
        let (mut db, view_id) = open_db_with_view("v-v16-label-only");
        let lg = sample_label_generator();
        let id = db
            .with_lifecycle_tx(|tx| insert(tx.conn(), view_id, "note", "tei-note", 0, "", Some(&lg)))
            .unwrap();

        let rows = db.with_lifecycle_tx(|tx| list_for_element(tx.conn(), view_id, "note")).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.id, id);
        assert_eq!(row.css_body, "");
        let got = row.label_generator.as_ref().expect("row must carry a label_generator");
        let want_json = serde_json::to_string(&lg).unwrap();
        let got_json = serde_json::to_string(got).unwrap();
        assert_eq!(got_json, want_json);
    }

    #[test]
    fn insert_row_can_carry_both_css_and_label() {
        let (mut db, view_id) = open_db_with_view("v-v16-both");
        let lg = sample_label_generator();
        let id = db
            .with_lifecycle_tx(|tx| {
                insert(tx.conn(), view_id, "milestone", "tei-milestone", 0, "color: gray;", Some(&lg))
            })
            .unwrap();

        let rows = db
            .with_lifecycle_tx(|tx| list_for_element(tx.conn(), view_id, "milestone"))
            .unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.id, id);
        assert_eq!(row.css_body, "color: gray;");
        assert!(row.label_generator.is_some());
    }

    #[test]
    fn update_label_generator_can_set_and_clear() {
        let (mut db, view_id) = open_db_with_view("v-v16-update-lg");
        let id = db
            .with_lifecycle_tx(|tx| insert(tx.conn(), view_id, "note", "tei-note", 0, "", None))
            .unwrap();

        // Set a label generator on a styling-only row.
        let lg = sample_label_generator();
        db.with_lifecycle_tx(|tx| update_label_generator(tx.conn(), id, Some(&lg)))
            .unwrap();
        let rows = db.with_lifecycle_tx(|tx| list_for_element(tx.conn(), view_id, "note")).unwrap();
        assert!(rows[0].label_generator.is_some());

        // Clear it again.
        db.with_lifecycle_tx(|tx| update_label_generator(tx.conn(), id, None)).unwrap();
        let rows = db.with_lifecycle_tx(|tx| list_for_element(tx.conn(), view_id, "note")).unwrap();
        assert!(rows[0].label_generator.is_none());
    }

    #[test]
    fn update_label_generator_missing_row_is_not_found() {
        let (mut db, _view_id) = open_db_with_view("v-v16-update-lg-missing");
        let err = db
            .with_lifecycle_tx(|tx| update_label_generator(tx.conn(), 999_999, Some(&sample_label_generator())))
            .unwrap_err();
        assert!(matches!(err, IrError::NotFound(_)));
    }

    // -----------------------------------------------------------
    // rows_scoped_to
    // -----------------------------------------------------------

    /// Insert a styling-only row and return its id.
    fn seed(db: &mut crate::ir::IrDb, view_id: ViewId, element: &str, selector: &str) -> i64 {
        db.with_lifecycle_tx(|tx| insert(tx.conn(), view_id, element, selector, 0, "color: red;", None))
            .unwrap()
    }

    #[test]
    fn rows_scoped_to_finds_the_canonically_scoped_row() {
        let (mut db, view_id) = open_db_with_view("v-scoped-basic");
        let scoped = seed(&mut db, view_id, "l", "tei-l.datei-slot-verses");
        seed(&mut db, view_id, "l", "tei-l");
        seed(&mut db, view_id, "p", "tei-p.datei-slot-notes");

        let found = db.with_lifecycle_tx(|tx| rows_scoped_to(tx.conn(), view_id, "verses")).unwrap();

        assert_eq!(found.rewritable.len(), 1, "only the scoped row matches");
        assert_eq!(found.rewritable[0].id, scoped);
        assert!(found.refused.is_empty());
    }

    #[test]
    fn rows_scoped_to_ignores_a_token_that_merely_shares_a_prefix() {
        let (mut db, view_id) = open_db_with_view("v-scoped-prefix");
        seed(&mut db, view_id, "l", "tei-l.datei-slot-verses-alt");

        let found = db.with_lifecycle_tx(|tx| rows_scoped_to(tx.conn(), view_id, "verses")).unwrap();

        assert!(
            found.rewritable.is_empty() && found.refused.is_empty(),
            "`verses-alt` is a different slot, not a match for `verses`"
        );
    }

    #[test]
    fn the_store_writers_refuse_a_root_relative_url() {
        let (mut db, view) = open_db_with_view("v_root_url");
        db.with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let id = insert(conn, view, "hi", "tei-hi", 0, "color: red", None)?;
            for body in ["background: url(/x)", "background: \\75rl(//h/x)"] {
                let r = insert(conn, view, "hi", "tei-hi", 1, body, None);
                assert!(matches!(r, Err(IrError::InvalidConfig(_))), "{r:?}");
                let r = update_body(conn, id, body);
                assert!(matches!(r, Err(IrError::InvalidConfig(_))), "{r:?}");
                let r = bulk_update_bodies(conn, &[(id, "color: blue".into()), (id, body.into())]);
                assert!(matches!(r, Err(IrError::InvalidConfig(_))), "{r:?}");
            }
            let rows = list_for_view(conn, view)?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].css_body, "color: red");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn rows_scoped_to_reports_a_custom_selector_as_refused() {
        let (mut db, view_id) = open_db_with_view("v-scoped-custom");
        // Descendant position, not the canonical leading compound.
        let custom = seed(&mut db, view_id, "l", ".datei-slot-verses tei-l");

        let found = db.with_lifecycle_tx(|tx| rows_scoped_to(tx.conn(), view_id, "verses")).unwrap();

        assert!(found.rewritable.is_empty());
        assert_eq!(found.refused.len(), 1, "reported, never rewritten");
        assert_eq!(found.refused[0].id, custom);
    }

    #[test]
    fn rows_scoped_to_refuses_a_row_scoped_to_another_slot() {
        let (mut db, view_id) = open_db_with_view("v-scoped-other");
        // Canonically scoped to `notes`, but mentions `verses` too, so
        // retargeting on `verses` would rewrite the wrong token.
        seed(&mut db, view_id, "l", "tei-l.datei-slot-notes .datei-slot-verses");

        let found = db.with_lifecycle_tx(|tx| rows_scoped_to(tx.conn(), view_id, "verses")).unwrap();

        assert!(found.rewritable.is_empty());
        assert_eq!(found.refused.len(), 1);
    }

    #[test]
    fn rows_scoped_to_is_empty_for_a_slot_nothing_styles() {
        let (mut db, view_id) = open_db_with_view("v-scoped-none");
        seed(&mut db, view_id, "l", "tei-l");

        let found = db.with_lifecycle_tx(|tx| rows_scoped_to(tx.conn(), view_id, "verses")).unwrap();

        assert!(found.rewritable.is_empty() && found.refused.is_empty());
    }
}
