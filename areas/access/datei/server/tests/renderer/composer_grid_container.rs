//! Phase 3 acceptance — the composer emits a single container CSS
//! block for views with a `page_setup_grids` row, and omits it
//! otherwise. Per v19 the block is invariant to row/item counts:
//!
//! ```css
//! .datei-grid {
//!     display: grid;
//!     grid-template-columns: repeat(12, 1fr);
//! }
//! ```
//!
//! Reference: `docs/specs/2026-07-16-refactor-page-setup-gui-redesign-plan.md`
//! §Phase 3 acceptance (lines 482–506).

#![allow(clippy::disallowed_methods)]

use datei_store_build::css_writer::compose_styles_css;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use tempfile::NamedTempFile;

fn open_db_with_view(slug: &str) -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view(slug).unwrap();
    (tmp, db, view)
}

#[test]
fn compose_styles_css_prepends_grid_block_before_layer2() {
    let (_tmp, mut db, view) = open_db_with_view("v");

    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        page_setup::add_first_row(tx.conn(), view)?;
        datei_store_build::ir::view_edited_styles::insert(tx.conn(), view, "body", "tei-body", 0, "color: red;", None)?;
        Ok::<(), IrError>(())
    })
    .unwrap();

    let default_css = "/* default */\n";
    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view, default_css))
        .unwrap();

    // Default layer first.
    assert!(css.starts_with("/* default */\n"), "default first: {css}");
    // Grid block appears before the Layer-2 rule.
    let grid_pos = css.find(".datei-grid").expect("grid block present");
    let layer2_pos = css.find("tei-body { color: red; }").expect("layer2 rule");
    assert!(
        grid_pos < layer2_pos,
        "grid before layer2; grid at {grid_pos}, layer2 at {layer2_pos}, css:\n{css}"
    );

    // The derived highlight rule is the same kind of citizen: emitted by
    // the composer, before Layer 2, so an operator's rule composes after.
    let hi_pos = css.find(datei_web::viewer::HIGHLIGHT_CLASS).expect("highlight block present");
    assert!(
        hi_pos < layer2_pos,
        "highlight before layer2; highlight at {hi_pos}, layer2 at {layer2_pos}, css:\n{css}"
    );

    // Zero specificity, or the default beats the bare `tei-{element}`
    // selectors Layer 2 is overwhelmingly made of — ordering alone does
    // not decide a cascade across specificity levels.
    assert!(
        css.contains(&format!(":where(.{})", datei_web::viewer::HIGHLIGHT_CLASS)),
        "the highlight default MUST be wrapped in `:where()` so any Layer-2 \
         rule overrides it without `!important`; css:\n{css}"
    );
}
