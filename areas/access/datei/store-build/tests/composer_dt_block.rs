//! The composer's DaTEI Table part-style block.
//!
//! Part styles are a **derived** block: computed from the view's table
//! definitions, emitted by the composer, never a configured Layer-2
//! row. Three properties are pinned here:
//!
//! 1. **What it emits** — one rule per styled part, keyed on the class token (the name) the printer
//!    stamps.
//! 2. **Where it sits** — before the Layer-2 rows, wrapped in `:where()`. Both matter: a bare class
//!    (0,1,0) would beat the `tei-{element}` selectors (0,0,1) Layer 2 is made of, so an operator
//!    restyling an element inside a painted cell would lose to the part style. Zero specificity
//!    plus earlier source order is what keeps parts stylable *and* overridable.
//! 3. **Staleness** — an asset composed before this block existed must not be served verbatim (see
//!    `stale_css_asset_regenerates.rs` for the read-path half of that contract).

use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use datei_store_build::processing::css_writer::{
    compose_dt_css, compose_styles_css, is_composed_by_current_writer, DT_WRITER_MARKER,
};
use tempfile::NamedTempFile;

fn open_view() -> (NamedTempFile, IrDb, ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v").unwrap();
    db.with_lifecycle_tx(|tx| page_setup::seed_default(tx.conn(), view)).unwrap();
    (tmp, db, view)
}

/// A definition whose table, row and one cell all carry styles, with
/// one unstyled cell to prove absence emits nothing.
fn styled_definition() -> DtTableDef {
    DtTableDef {
        name: "verses".into(),
        containment_path: None,
        file_ids_json: None,
        restrict_to_current_chunk: true,
        condition: "true".into(),
        style_json: Some(r#"{"margin":"1em 0"}"#.into()),
        rows: vec![DtRowDef {
            name: "verse-line".into(),
            picker_element: "l".into(),
            filter_json: None,
            condition: "true".into(),
            style_json: Some(r#"{"display":"block","font-style":"italic"}"#.into()),
            level: None,
            cells: vec![
                DtCellDef { condition: "true".into(), value_json: None, style_json: None },
                DtCellDef {
                    condition: "true".into(),
                    value_json: None,
                    style_json: Some(
                        r#"{"border-bottom":"1px solid","raw":"margin-top: .5rem; margin-bottom: .5rem"}"#.into(),
                    ),
                },
            ],
        }],
    }
}

fn save(db: &mut IrDb, view: ViewId, def: &DtTableDef) {
    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        let id = dt_tables::create_table(tx.conn(), view, &def.name)?;
        dt_tables::save_definition(tx.conn(), id, def)
    })
    .unwrap();
}

#[test]
fn styled_parts_compose_one_zero_specificity_rule_each() {
    let (_tmp, mut db, view) = open_view();
    save(&mut db, view, &styled_definition());

    let block = db
        .with_lifecycle_tx(|tx| compose_dt_css(tx.conn(), view))
        .unwrap()
        .expect("styled parts compose a block");

    // Class tokens are the names themselves, as the printer stamps them.
    assert!(
        block.contains(":where(.datei-table-verses) { margin: 1em 0; }"),
        "table rule missing: {block}"
    );
    assert!(
        block.contains(":where(.datei-table-row-verse-line) {"),
        "row rule missing: {block}"
    );
    assert!(
        block.contains(":where(.datei-table-cell-verse-line-2) {"),
        "styled cell rule missing at its definition index: {block}"
    );
    // The unstyled first cell emits nothing at all.
    assert!(
        !block.contains("datei-table-cell-verse-line-1"),
        "an unstyled part must emit no rule: {block}"
    );
    // `raw` declarations ride along with the mapped properties.
    assert!(
        block.contains("border-bottom: 1px solid;") && block.contains("margin-top: .5rem;"),
        "raw declarations missing: {block}"
    );
    // Every emitted selector is zero-specificity.
    for line in block.lines().filter(|l| l.contains('{')) {
        assert!(
            line.trim_start().starts_with(":where("),
            "part selectors must be :where()-wrapped: {line}"
        );
    }
}

#[test]
fn declarations_compose_in_sorted_property_order() {
    let (_tmp, mut db, view) = open_view();
    let mut def = styled_definition();
    def.style_json = Some(r#"{"color":"red","background":"blue"}"#.into());
    save(&mut db, view, &def);

    let block = db
        .with_lifecycle_tx(|tx| compose_dt_css(tx.conn(), view))
        .unwrap()
        .expect("styled parts compose a block");

    assert!(
        block.contains(":where(.datei-table-verses) { background: blue; color: red; }"),
        "{block}"
    );
}

#[test]
fn a_view_without_styled_parts_composes_no_block() {
    let (_tmp, mut db, view) = open_view();
    // No definitions at all.
    assert!(db.with_lifecycle_tx(|tx| compose_dt_css(tx.conn(), view)).unwrap().is_none());

    // A definition with no styles anywhere is the same case.
    let mut def = styled_definition();
    def.style_json = None;
    def.rows[0].style_json = None;
    def.rows[0].cells[1].style_json = None;
    save(&mut db, view, &def);
    assert!(db.with_lifecycle_tx(|tx| compose_dt_css(tx.conn(), view)).unwrap().is_none());
}

#[test]
fn the_block_precedes_the_layer_two_rows() {
    let (_tmp, mut db, view) = open_view();
    save(&mut db, view, &styled_definition());
    // A Layer-2 row for a TEI element that could appear inside a cell.
    db.with_lifecycle_tx(|tx| {
        datei_store_build::ir::view_edited_styles::insert(
            tx.conn(),
            view,
            "hi",
            "tei-hi",
            0,
            "font-weight: bold;",
            None,
        )
    })
    .unwrap();

    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view, "/* default */"))
        .unwrap();

    let part_rule = css.find(":where(.datei-table-row-verse-line)").expect("part rule composed");
    let layer2 = css.find("tei-hi {").expect("layer-2 row composed");
    assert!(
        part_rule < layer2,
        "the part block must compose before Layer 2 so an operator's \
         element rule wins on ties:\n{css}"
    );
}

/// An operator's element rule reaches TEI markup *inside* a painted
/// cell, and a `datei-table-*`-scoped rule they write beats the part style.
///
/// The two facts are one mechanism seen from both sides. `subtree` mode
/// emits the same `tei-{element}` wrappers the picker path does, so a
/// Layer-2 row on `tei-hi` already applies inside a cell — nothing
/// scopes it out. And because every part rule is `:where(…)` — (0,0,0) —
/// any real selector an operator writes outranks it, whichever order
/// the two land in. Order is what the test above pins; this is the
/// stronger half, and the one an operator actually relies on.
#[test]
fn an_element_rule_reaches_inside_a_cell_and_a_scoped_override_wins() {
    let (_tmp, mut db, view) = open_view();
    save(&mut db, view, &styled_definition());
    db.with_lifecycle_tx(|tx| -> Result<(), IrError> {
        // An ordinary edited-layer row…
        datei_store_build::ir::view_edited_styles::insert(
            tx.conn(),
            view,
            "hi",
            "tei-hi",
            0,
            "font-weight: bold;",
            None,
        )?;
        // …and a deliberate `datei-table-*`-scoped override of the row style.
        datei_store_build::ir::view_edited_styles::insert(
            tx.conn(),
            view,
            "hi",
            ".datei-table-row-verse-line tei-hi",
            1,
            "font-style: normal;",
            None,
        )?;
        Ok(())
    })
    .unwrap();

    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view, "/* default */"))
        .unwrap();

    // The element rule is composed as written — the part block does not
    // rewrite, scope or suppress it, so it applies to cell content.
    assert!(
        css.contains("tei-hi {"),
        "an element style rule must survive composition intact so it \
         applies inside painted cells:\n{css}"
    );
    // The override is composed as written too, keeping its descendant
    // combinator: (0,1,1) against the part rule's (0,0,0).
    assert!(
        css.contains(".datei-table-row-verse-line tei-hi {"),
        "a datei-table-*-scoped override must compose as written:\n{css}"
    );

    // The part rule it overrides carries zero specificity. That, not
    // source order, is what makes the override win: `:where()` means
    // even a single class or element selector outranks it.
    let part_rule = css.find(":where(.datei-table-row-verse-line)").expect("part rule composed");
    assert!(
        css[part_rule..].starts_with(":where(.datei-table-row-verse-line) {"),
        "the part rule must be wrapped in :where() — an unwrapped \
         `.datei-table-row-verse-line` is (0,1,0) and would beat an operator's \
         `tei-hi` element rule:\n{css}"
    );
    // No rule in the derived block escapes the wrapper. Scoped to the
    // block itself: the operator's own `.datei-table-…` override above is a
    // Layer-2 row and is *supposed* to carry real specificity.
    let block = db
        .with_lifecycle_tx(|tx| compose_dt_css(tx.conn(), view))
        .unwrap()
        .expect("the styled definition composes a block");
    for rule in block.lines().filter(|l| l.contains('{')) {
        assert!(
            rule.trim_start().starts_with(":where("),
            "every part rule must be zero-specificity, else an operator \
             cannot override it; found:\n{rule}"
        );
    }
}

#[test]
fn an_asset_composed_before_part_styles_is_stale() {
    let (_tmp, mut db, view) = open_view();
    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view, "/* default */"))
        .unwrap();

    // What this composer produces must read as current, or every read
    // regenerates forever.
    assert!(
        is_composed_by_current_writer(&css),
        "current output must be recognised as current:\n{css}"
    );
    // The marker is unconditional: this view has no styled parts, so
    // the rules are absent — and the marker is still there, which is
    // what lets the staleness check work at all.
    assert!(
        db.with_lifecycle_tx(|tx| compose_dt_css(tx.conn(), view)).unwrap().is_none(),
        "fixture has no styled parts"
    );
    assert!(
        css.contains(DT_WRITER_MARKER),
        "the marker must be emitted even with no styled parts:\n{css}"
    );

    // An older writer's output: everything except the marker.
    let previous = css.replace(DT_WRITER_MARKER, "");
    assert!(
        !is_composed_by_current_writer(&previous),
        "an asset without the part-style marker must read as stale"
    );
}

/// The composed (served) stylesheet carries the default-hide rule for the
/// empty-table marker. This is what makes the presenter hide it — the rule
/// must reach `compose_styles_css`'s output, not merely exist as a source
/// string (an earlier version put it in a preamble that never reaches the
/// served CSS).
#[test]
fn the_composed_css_hides_the_empty_table_marker() {
    let (_tmp, mut db, view) = open_view();
    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view, "/* default */"))
        .unwrap();
    assert!(
        css.contains(".datei-table-empty { display: none; }"),
        "the served stylesheet must hide .datei-table-empty so the presenter shows \
         nothing:\n{css}"
    );
}

/// The operator's column-control CSS lands verbatim after the Layer-2 rows,
/// behind an unconditional marker; with none stored only the marker remains.
#[test]
fn column_control_css_is_appended_after_layer2_behind_its_marker() {
    use datei_store_build::ir::view_config::{self, ViewConfigKey};
    use datei_store_build::processing::css_writer::COLUMN_CONTROL_WRITER_MARKER;

    let (_tmp, mut db, view) = open_view();
    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view, "/* default */"))
        .unwrap();
    assert!(
        css.trim_end().ends_with(COLUMN_CONTROL_WRITER_MARKER),
        "with no CSS stored the marker is the tail:\n{css}"
    );

    let text = ".col-ctl > a { color: red !important; }";
    db.with_lifecycle_tx(|tx| view_config::set(tx, view, &ViewConfigKey::ViewColumnControlCss, &text.to_string()))
        .unwrap();
    let css = db
        .with_lifecycle_tx(|tx| compose_styles_css(tx.conn(), view, "/* default */"))
        .unwrap();
    let marker_at = css.find(COLUMN_CONTROL_WRITER_MARKER).expect("marker");
    let text_at = css.find(text).expect("stored css verbatim");
    assert!(marker_at < text_at, "css follows the marker:\n{css}");
    assert!(css.trim_end().ends_with(text), "css is the tail:\n{css}");

    let previous = css.replace(COLUMN_CONTROL_WRITER_MARKER, "");
    assert!(
        !is_composed_by_current_writer(&previous),
        "an asset without the column-control marker must read as stale"
    );
}
