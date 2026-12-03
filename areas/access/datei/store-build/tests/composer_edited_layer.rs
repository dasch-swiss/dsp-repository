//! Integration test for Phase 4 of the 2026-06-23 Elements-tab style-editor
//! plan: the CSS composer (`compose_styles_css`) reads rules from
//! `view_edited_styles` in `(element, order_idx)` order and emits them
//! verbatim between the structural-default layer and the visibility layer.
//!
//! This is the load-bearing assertion of the new composer:
//! - Default-CSS layer comes first.
//! - Edited rows follow in deterministic order.
//! - Multiple variants for the same element produce multiple rules.
//! - Reordering rows changes emitted order.
//! - A view with no edited rows still produces valid CSS (defaults only).

use datei_store_build::css_writer::compose_styles_css;
use datei_store_build::ir::types::ViewId;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_edited_styles, IrDb};
use tempfile::NamedTempFile;

/// Open a fresh IR DB with one view; keep the tempfile alive for the
/// returned db's lifetime by leaking the handle.
fn open_db_with_view(slug: &str) -> (IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view_id = db.ensure_view(slug).unwrap();
    std::mem::forget(tmp);
    (db, view_id)
}

#[test]
fn composer_emits_two_hi_variants_in_order() {
    let (mut db, view_id) = open_db_with_view("v1");

    db.with_lifecycle_tx(|tx| {
        // Two variants for `<hi>`, inserted intentionally in reverse
        // order to prove the composer sorts by `order_idx`, not by
        // insertion order.
        view_edited_styles::insert(
            tx.conn(),
            view_id,
            "hi",
            "tei-hi[data-rend=\"italic\"]",
            1,
            "font-style: italic;",
            None,
        )?;
        view_edited_styles::insert(
            tx.conn(),
            view_id,
            "hi",
            "tei-hi[data-rend=\"super\"]",
            0,
            "vertical-align: super;",
            None,
        )?;
        Ok(())
    })
    .unwrap();

    let default_css = "/* default block */\n";

    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view_id, default_css))
        .unwrap();

    // Default-layer is emitted first.
    assert!(
        css.starts_with("/* default block */\n"),
        "default-layer CSS should be emitted first; got: {css}"
    );

    // Both rules emitted, with `order_idx = 0` ahead of `order_idx = 1`.
    let super_pos = css.find("tei-hi[data-rend=\"super\"]").expect("super rule emitted");
    let italic_pos = css.find("tei-hi[data-rend=\"italic\"]").expect("italic rule emitted");
    assert!(
        super_pos < italic_pos,
        "order_idx=0 (super) should appear before order_idx=1 (italic); \
         super at {super_pos}, italic at {italic_pos}; css:\n{css}"
    );

    // The CSS bodies are emitted verbatim, wrapped in `{ ... }`.
    assert!(css.contains("{ vertical-align: super; }"));
    assert!(css.contains("{ font-style: italic; }"));
}

#[test]
fn composer_with_no_edited_rows_emits_defaults_only() {
    let (mut db, view_id) = open_db_with_view("v2");

    let default_css = "tei-body { font-family: sans-serif; }\n";

    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view_id, default_css))
        .unwrap();

    assert!(css.starts_with("tei-body { font-family: sans-serif; }"));
    assert!(
        !css.contains("data-rend"),
        "should not contain any data-rend selector when no edited rows exist: {css}"
    );
}

#[test]
fn composer_respects_swap_order_after_reorder() {
    let (mut db, view_id) = open_db_with_view("v3");

    let (id_a, id_b) = db
        .with_lifecycle_tx(|tx| {
            let a = view_edited_styles::insert(
                tx.conn(),
                view_id,
                "head",
                "tei-head[data-type=\"main\"]",
                0,
                "font-size: 2em;",
                None,
            )?;
            let b = view_edited_styles::insert(
                tx.conn(),
                view_id,
                "head",
                "tei-head[data-type=\"sub\"]",
                1,
                "font-size: 1.5em;",
                None,
            )?;
            Ok((a, b))
        })
        .unwrap();

    let default_css = "";

    let before = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view_id, default_css))
        .unwrap();
    let main_pos_before = before.find("data-type=\"main\"").unwrap();
    let sub_pos_before = before.find("data-type=\"sub\"").unwrap();
    assert!(main_pos_before < sub_pos_before, "before swap: main < sub");

    db.with_lifecycle_tx(|tx| view_edited_styles::swap_order(tx.conn(), id_a, id_b))
        .unwrap();

    let after = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view_id, default_css))
        .unwrap();
    let main_pos_after = after.find("data-type=\"main\"").unwrap();
    let sub_pos_after = after.find("data-type=\"sub\"").unwrap();
    assert!(
        sub_pos_after < main_pos_after,
        "after swap: sub should now precede main; css:\n{after}"
    );
}

#[test]
fn composer_emits_default_then_edited_rows() {
    // End-to-end layer ordering: structural defaults → edited rows.
    // There is no longer a synthesised Layer-3 visibility pass; hiding
    // is expressed as an editable Layer-2 row like any other rule.
    let (mut db, view_id) = open_db_with_view("v4");

    db.with_lifecycle_tx(|tx| {
        view_edited_styles::insert(tx.conn(), view_id, "hi", "tei-hi", 0, "font-weight: bold;", None)?;
        // A `display: none` row in the edited layer, simulating an
        // Elements-tab "hide" toggle.
        view_edited_styles::insert(tx.conn(), view_id, "del", "tei-del", 0, "display: none;", None)?;
        Ok(())
    })
    .unwrap();

    let default_css = "/* DEFAULT-MARKER */\n";

    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view_id, default_css))
        .unwrap();

    let default_pos = css.find("/* DEFAULT-MARKER */").expect("default present");
    let hi_pos = css.find("tei-hi").expect("edited hi rule present");
    let del_pos = css.find("tei-del").expect("edited del rule present");

    assert!(
        default_pos < hi_pos && default_pos < del_pos,
        "default layer must come before any edited row; \
         default={default_pos}, hi={hi_pos}, del={del_pos}; css:\n{css}"
    );

    // No `!important` may be emitted by the composer — the cascade is
    // authoritative.
    assert!(!css.contains("!important"), "composer must not emit !important; css:\n{css}");
}
