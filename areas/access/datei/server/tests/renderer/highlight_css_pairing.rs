//! The stamped marker token and the CSS rule that targets it must agree.
//!
//! `src/viewer` owns the token (`HIGHLIGHT_CLASS`) and stamps it into the
//! DOM; `src/processing/css_writer` writes the same token as a **literal**
//! in `HIGHLIGHT_CSS`. The literal is deliberate: `processing` depends on
//! `viewer` nowhere else, and importing the constant would create that
//! edge for a nine-character string.
//!
//! The cost of the literal is drift, and drift here is silent — the class
//! still lands in the DOM, no test fails, and the highlight simply stops
//! being visible. This file is what makes it loud instead.

use datei_store_build::processing::css_writer::HIGHLIGHT_CSS;
use datei_web::viewer::HIGHLIGHT_CLASS;

#[test]
fn the_default_rule_targets_the_token_the_renderer_stamps() {
    assert!(
        HIGHLIGHT_CSS.contains(&format!(".{HIGHLIGHT_CLASS}")),
        "`HIGHLIGHT_CSS` must target `.{HIGHLIGHT_CLASS}` — the token \
         `render_grid_cell_body` stamps. These are two independent literals in \
         two module trees; if they drift the stylesheet targets nothing \
         and nothing else fails. Got: {HIGHLIGHT_CSS}"
    );
}

/// Zero specificity is what lets an operator's Layer-2 rule win. Layer 2
/// is overwhelmingly bare `tei-{element}` selectors (0,0,1), which a
/// plain class (0,1,0) beats regardless of source order.
#[test]
fn the_default_rule_has_zero_specificity() {
    assert!(
        HIGHLIGHT_CSS.contains(&format!(":where(.{HIGHLIGHT_CLASS})")),
        "the rule must be wrapped in `:where()`; got: {HIGHLIGHT_CSS}"
    );
}

/// The emitter diverts `datei-behaviour-*` and `datei-level-*` out of `class`
/// into `data-*` attributes. A marker starting with either would vanish
/// from `class` and forge a bogus `data-behaviour`.
#[test]
fn the_marker_avoids_the_projected_prefixes() {
    for prefix in ["datei-behaviour-", "datei-level-"] {
        assert!(
            !HIGHLIGHT_CLASS.starts_with(prefix),
            "`{HIGHLIGHT_CLASS}` must not start with `{prefix}` — the emitter \
             projects that prefix into a data attribute instead of `class`"
        );
    }
}
