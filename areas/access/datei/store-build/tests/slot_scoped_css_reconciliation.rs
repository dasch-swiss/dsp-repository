//! A slot must not inherit a dead slot's styling.
//!
//! A slot's CSS class is its name
//! and never stored, and `view_edited_styles` has no `slot_id` — the
//! only link from a rule to its slot is the text `.datei-slot-{token}`
//! inside `selector`. So deleting a slot used to leave its rules keyed
//! on a name that was now free, and **a later slot taking that name
//! inherited them**. A rename was the same thing in one step.
//!
//! The reconcilers close that. On delete the operator chooses whether
//! the rules are kept (unscoped) or deleted — neither is derivable from
//! the slot write, because a rule may have been written about the slot
//! or about the elements inside it. On rename they follow the slot,
//! because the operator's intent plainly survives a rename.
//!
//! The test that matters here is
//! `a_new_slot_does_not_inherit_a_deleted_slots_styling`: it is the
//! scenario the hazard describes, and it is what would have caught it.

use datei_store_build::ir::page_setup::{self, SlotFlags};
use datei_store_build::ir::types::ViewId;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_edited_styles, IrDb};
use datei_store_build::pipeline::{reconcile_deleted_slot_css, retarget_renamed_slot_css, SlotCssDisposition};
use tempfile::NamedTempFile;

/// Open a fresh IR DB with one view. Mirrors `page_setup_crud.rs`.
fn open_db_with_view(slug: &str) -> (IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view_id = db.ensure_view(slug).unwrap();
    std::mem::forget(tmp);
    (db, view_id)
}

fn create_slot(db: &mut IrDb, view_id: ViewId, name: &str) -> datei_store_build::ir::types::SlotId {
    db.with_lifecycle_tx(|tx| {
        page_setup::create_slot(
            tx.conn(),
            view_id,
            name,
            datei_store_build::ir::SlotKind::Text,
            SlotFlags::default(),
            "l",
            None,
        )
    })
    .unwrap()
}

/// Seed one Layer-2 row and return its id.
fn style(db: &mut IrDb, view_id: ViewId, element: &str, selector: &str, body: &str) -> i64 {
    db.with_lifecycle_tx(|tx| view_edited_styles::insert(tx.conn(), view_id, element, selector, 0, body, None))
        .unwrap()
}

/// Every selector in the view, for asserting what survived.
fn selectors(db: &mut IrDb, view_id: ViewId) -> Vec<String> {
    db.with_lifecycle_tx(|tx| view_edited_styles::list_for_view(tx.conn(), view_id))
        .unwrap()
        .into_iter()
        .map(|r| r.selector)
        .collect()
}

// ---------------------------------------------------------------
// The hazard itself
// ---------------------------------------------------------------

/// Style a slot, delete it, create a new slot with the same name, and
/// assert the new slot carries none of the old styling — under either
/// disposition, because both remove the old token.
#[test]
fn a_new_slot_does_not_inherit_a_deleted_slots_styling() {
    for (disposition, label) in [
        (SlotCssDisposition::KeepUnscoped, "kept unscoped"),
        (SlotCssDisposition::Delete, "deleted"),
    ] {
        let (mut db, view_id) = open_db_with_view("v-hazard");

        // 1. A slot named "verses", styled crimson.
        let slot = create_slot(&mut db, view_id, "verses");
        style(&mut db, view_id, "l", "tei-l.datei-slot-verses", "color: crimson;");

        // 2. Delete it, reconciling as the operator asked.
        let token = "verses";
        db.with_lifecycle_tx(|tx| {
            page_setup::delete_slot(tx.conn(), slot)?;
            reconcile_deleted_slot_css(tx, view_id, token, disposition)
        })
        .unwrap();

        // 3. A new, unrelated slot takes the freed name.
        create_slot(&mut db, view_id, "verses");

        // Nothing in the view still targets the new slot's class.
        let after = selectors(&mut db, view_id);
        assert!(
            !after.iter().any(|s| s.contains("datei-slot-verses")),
            "the new slot inherited the old slot's rule ({label}): {after:?}"
        );
    }
}

// ---------------------------------------------------------------
// Delete: the two dispositions
// ---------------------------------------------------------------

#[test]
fn keep_unscoped_preserves_the_rule_and_its_body() {
    let (mut db, view_id) = open_db_with_view("v-keep");
    let slot = create_slot(&mut db, view_id, "verses");
    let row = style(&mut db, view_id, "l", "tei-l.datei-slot-verses", "color: crimson;");

    let outcome = db
        .with_lifecycle_tx(|tx| {
            page_setup::delete_slot(tx.conn(), slot)?;
            reconcile_deleted_slot_css(tx, view_id, "verses", SlotCssDisposition::KeepUnscoped)
        })
        .unwrap();

    assert_eq!(outcome.rewritten, 1);
    assert_eq!(outcome.deleted, 0);
    assert_eq!(outcome.refused, 0);

    let kept = db
        .with_lifecycle_tx(|tx| view_edited_styles::fetch_by_id(tx.conn(), row))
        .unwrap();
    assert_eq!(kept.selector, "tei-l", "the scope is stripped, not the rule");
    assert_eq!(kept.css_body, "color: crimson;", "the body is untouched");
}

#[test]
fn delete_removes_the_rows() {
    let (mut db, view_id) = open_db_with_view("v-delete");
    let slot = create_slot(&mut db, view_id, "verses");
    style(&mut db, view_id, "l", "tei-l.datei-slot-verses", "color: crimson;");
    style(&mut db, view_id, "l", "tei-l", "margin: 0;");

    let outcome = db
        .with_lifecycle_tx(|tx| {
            page_setup::delete_slot(tx.conn(), slot)?;
            reconcile_deleted_slot_css(tx, view_id, "verses", SlotCssDisposition::Delete)
        })
        .unwrap();

    assert_eq!(outcome.deleted, 1);
    assert_eq!(outcome.rewritten, 0);
    assert_eq!(
        selectors(&mut db, view_id),
        vec!["tei-l".to_string()],
        "only the scoped row goes; the unscoped one is not collateral"
    );
}

/// The common case: no scoped rules at all. Nothing is touched, and the
/// outcome reports nothing — which is what lets a caller leave its
/// output exactly as it was before this feature.
#[test]
fn a_slot_with_no_scoped_rules_reconciles_to_nothing() {
    let (mut db, view_id) = open_db_with_view("v-empty");
    let slot = create_slot(&mut db, view_id, "verses");
    style(&mut db, view_id, "l", "tei-l", "margin: 0;");

    let outcome = db
        .with_lifecycle_tx(|tx| {
            page_setup::delete_slot(tx.conn(), slot)?;
            reconcile_deleted_slot_css(tx, view_id, "verses", SlotCssDisposition::KeepUnscoped)
        })
        .unwrap();

    assert!(outcome.is_empty(), "nothing to report: {outcome:?}");
    assert_eq!(selectors(&mut db, view_id), vec!["tei-l".to_string()]);
}

/// A selector the rewriter does not model is reported and left exactly
/// as it was — under **both** dispositions. Deleting a selector nobody
/// parsed is the one action no operator asked for.
#[test]
fn a_custom_selector_is_reported_and_never_touched() {
    for disposition in [SlotCssDisposition::KeepUnscoped, SlotCssDisposition::Delete] {
        let (mut db, view_id) = open_db_with_view("v-custom");
        let slot = create_slot(&mut db, view_id, "verses");
        // Descendant position: not the canonical leading compound.
        style(&mut db, view_id, "l", ".datei-slot-verses tei-l", "color: crimson;");

        let outcome = db
            .with_lifecycle_tx(|tx| {
                page_setup::delete_slot(tx.conn(), slot)?;
                reconcile_deleted_slot_css(tx, view_id, "verses", disposition)
            })
            .unwrap();

        assert_eq!(outcome.refused, 1, "{disposition:?}");
        assert_eq!(outcome.rewritten, 0);
        assert_eq!(outcome.deleted, 0);
        assert_eq!(
            selectors(&mut db, view_id),
            vec![".datei-slot-verses tei-l".to_string()],
            "left verbatim for the operator to fix by hand ({disposition:?})"
        );
    }
}

// ---------------------------------------------------------------
// Rename
// ---------------------------------------------------------------

#[test]
fn a_rename_carries_the_rules_to_the_new_token() {
    let (mut db, view_id) = open_db_with_view("v-rename");
    let slot = create_slot(&mut db, view_id, "verses");
    style(&mut db, view_id, "l", "tei-l.datei-slot-verses", "color: crimson;");

    let outcome = db
        .with_lifecycle_tx(|tx| {
            page_setup::update_slot(tx.conn(), slot, "stanzas", SlotFlags::default(), "l", None)?;
            retarget_renamed_slot_css(tx, view_id, "verses", "stanzas")
        })
        .unwrap();

    assert_eq!(outcome.rewritten, 1);
    assert_eq!(
        selectors(&mut db, view_id),
        vec!["tei-l.datei-slot-stanzas".to_string()],
        "the rule follows the slot"
    );
}

/// Renaming slot A does not disturb slot B's rules.
#[test]
fn a_rename_leaves_another_slots_rules_alone() {
    let (mut db, view_id) = open_db_with_view("v-rename-other");
    let verses = create_slot(&mut db, view_id, "verses");
    create_slot(&mut db, view_id, "notes");
    style(&mut db, view_id, "l", "tei-l.datei-slot-verses", "color: crimson;");
    style(&mut db, view_id, "p", "tei-p.datei-slot-notes", "color: navy;");

    db.with_lifecycle_tx(|tx| {
        page_setup::update_slot(tx.conn(), verses, "stanzas", SlotFlags::default(), "l", None)?;
        retarget_renamed_slot_css(tx, view_id, "verses", "stanzas")
    })
    .unwrap();

    let after = selectors(&mut db, view_id);
    assert!(after.contains(&"tei-l.datei-slot-stanzas".to_string()));
    assert!(
        after.contains(&"tei-p.datei-slot-notes".to_string()),
        "the other slot's rule is untouched: {after:?}"
    );
}

// ---------------------------------------------------------------
// Transactionality
// ---------------------------------------------------------------

/// The reconciliation runs in the caller's transaction and opens no
/// savepoint, so a later failure in the same tx rolls the rewrite back
/// with the slot delete. Otherwise a failed delete could still have
/// mangled the operator's CSS.
#[test]
fn a_failure_after_reconciling_rolls_the_rewrite_back() {
    let (mut db, view_id) = open_db_with_view("v-rollback");
    let slot = create_slot(&mut db, view_id, "verses");
    style(&mut db, view_id, "l", "tei-l.datei-slot-verses", "color: crimson;");

    let err = db.with_lifecycle_tx(|tx| -> Result<(), datei_store_build::ir::IrError> {
        page_setup::delete_slot(tx.conn(), slot)?;
        reconcile_deleted_slot_css(tx, view_id, "verses", SlotCssDisposition::Delete)?;
        Err(datei_store_build::ir::IrError::not_found("forced failure"))
    });
    assert!(err.is_err());

    assert_eq!(
        selectors(&mut db, view_id),
        vec!["tei-l.datei-slot-verses".to_string()],
        "the row is back, because the whole tx rolled back"
    );
    assert!(
        db.with_lifecycle_tx(|tx| page_setup::list_slots(tx.conn(), view_id))
            .unwrap()
            .iter()
            .any(|s| s.name == "verses"),
        "and so is the slot"
    );
}

/// Unscoping rewrites `selector` but not `element`, and the two must
/// stay consistent: `element` is the grouping key the composer and the
/// element listing both key on, so a rule whose selector no longer names
/// its element would group under a heading it cannot match.
#[test]
fn unscoping_keeps_the_row_grouped_under_its_element() {
    let (mut db, view_id) = open_db_with_view("v-element-key");
    let slot = create_slot(&mut db, view_id, "verses");
    let row = style(&mut db, view_id, "l", "tei-l.datei-slot-verses", "color: crimson;");

    db.with_lifecycle_tx(|tx| {
        page_setup::delete_slot(tx.conn(), slot)?;
        reconcile_deleted_slot_css(tx, view_id, "verses", SlotCssDisposition::KeepUnscoped)
    })
    .unwrap();

    let kept = db
        .with_lifecycle_tx(|tx| view_edited_styles::fetch_by_id(tx.conn(), row))
        .unwrap();
    assert_eq!(kept.element, "l", "the grouping key is untouched");
    assert!(
        kept.selector.starts_with("tei-l"),
        "and the selector still names that element: {}",
        kept.selector
    );
}

/// Unscoping can leave two rows with the same selector. That is the
/// accepted outcome of the operator's choice, and it must compose
/// deterministically rather than one row shadowing the other by
/// accident: rows emit in `(element, order_idx)` order, so the later
/// one wins by ordinary cascade.
#[test]
fn unscoping_into_a_duplicate_selector_is_allowed_and_ordered() {
    let (mut db, view_id) = open_db_with_view("v-duplicate");
    let slot = create_slot(&mut db, view_id, "verses");
    // An existing plain rule for the same element, ordered first.
    style(&mut db, view_id, "l", "tei-l", "color: black;");
    let scoped = db
        .with_lifecycle_tx(|tx| {
            view_edited_styles::insert(tx.conn(), view_id, "l", "tei-l.datei-slot-verses", 1, "color: crimson;", None)
        })
        .unwrap();

    db.with_lifecycle_tx(|tx| {
        page_setup::delete_slot(tx.conn(), slot)?;
        reconcile_deleted_slot_css(tx, view_id, "verses", SlotCssDisposition::KeepUnscoped)
    })
    .unwrap();

    let rows = db
        .with_lifecycle_tx(|tx| view_edited_styles::list_for_view(tx.conn(), view_id))
        .unwrap();
    assert_eq!(rows.len(), 2, "both rows survive");
    assert!(
        rows.iter().all(|r| r.selector == "tei-l"),
        "and now share a selector: {:?}",
        rows.iter().map(|r| &r.selector).collect::<Vec<_>>()
    );
    // `list_for_view` orders by (element, order_idx), which is the
    // order the composer emits in — so the unscoped rule composes last
    // and wins, not by chance but by its order_idx.
    assert_eq!(
        rows.last().map(|r| r.id),
        Some(scoped),
        "the later row is the formerly-scoped one"
    );
}

/// Deriving the class token from the URL's view instead of the slot's
/// own is how reconciliation gets silently skipped.
///
/// `delete_slot` and `update_slot` are keyed on the slot id alone —
/// `update_slot` resolves the slot's real view internally via
/// `get_slot`. So a lookup scoped to some *other* view finds nothing,
/// yields no token, and the write proceeds unreconciled: the rules stay
/// keyed on a name that is now free, which is precisely the hazard.
///
/// This asserts the storage-level fact the handlers must respect:
/// `get_slot` is the correct read, and it is view-independent.
#[test]
fn the_token_comes_from_the_slots_own_view_not_the_callers() {
    let (mut db, view_a) = open_db_with_view("v-two-views-a");
    let view_b = db.ensure_view("v-two-views-b").unwrap();

    let slot = create_slot(&mut db, view_a, "verses");
    style(&mut db, view_a, "l", "tei-l.datei-slot-verses", "color: crimson;");

    // A lookup scoped to the wrong view finds nothing — the shape that
    // produced `token = None` and skipped reconciliation.
    let by_wrong_view = db
        .with_lifecycle_tx(|tx| page_setup::list_slots(tx.conn(), view_b))
        .unwrap()
        .into_iter()
        .find(|s| s.id == slot);
    assert!(by_wrong_view.is_none(), "a view-scoped list cannot see another view's slot");

    // `get_slot` is keyed on the id alone and carries the real view, so
    // it is the read that cannot produce a false `None`.
    let found = db
        .with_lifecycle_tx(|tx| page_setup::get_slot(tx.conn(), slot))
        .unwrap()
        .expect("get_slot is view-independent");
    assert_eq!(found.view_id, view_a, "and it reports the owning view");
    assert_eq!(found.name, "verses");

    // Reconciling against the slot's own view does the work.
    let outcome = db
        .with_lifecycle_tx(|tx| {
            page_setup::delete_slot(tx.conn(), slot)?;
            reconcile_deleted_slot_css(tx, found.view_id, "verses", SlotCssDisposition::KeepUnscoped)
        })
        .unwrap();
    assert_eq!(outcome.rewritten, 1, "the rule is reconciled, not stranded");
    assert_eq!(
        selectors(&mut db, view_a),
        vec!["tei-l".to_string()],
        "no row left keyed on the freed name"
    );
}
