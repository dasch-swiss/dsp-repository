//! Column headings come from the view's generator, not from a fixed
//! element name.
//!
//! `tests/declaration_eval_context.rs` tests the reader that makes a
//! stored declaration labellable. This file tests the heading a reader
//! actually sees: the same five shapes reaching the painted grid,
//! plus the configuration that chooses which part of a declaration
//! names a column.

#![allow(clippy::disallowed_methods)]

use std::collections::HashSet;
use std::sync::Arc;

use datei_store_build::config::{LabelGenerator, LabelPart, Occurrence, Target};
use datei_store_build::ir::driven_grid::{DrivenBandDef, DrivenGridDef};
use datei_store_build::ir::dt_tables::DtCellDef;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use datei_web::viewer::driven_printer::render_driven_grid;
use datei_web::viewer::dt_printer::{DtRenderCtx, RequestParams};
use tempfile::TempDir;

struct Fixture {
    _tmp: TempDir,
    db: IrDb,
    view: ViewId,
}

/// A one-window, one-column grid whose column carries `decl` as its
/// stored declaration. Nothing is painted into the cells: the heading
/// row is the subject.
fn seed(decl: &str) -> Fixture {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open");
    let view = db.ensure_view("driven").expect("view");

    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        conn.execute(
            "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
             VALUES (?1, 'win1', 0, NULL)",
            rusqlite::params![view.0],
        )?;
        conn.execute(
            "INSERT INTO driven_column (view_id, window_id, col_id, sort_index) \
             VALUES (?1, 'win1', 'w1', 0)",
            rusqlite::params![view.0],
        )?;
        conn.execute(
            "INSERT INTO driven_column_meta (view_id, col_id, decl_json) \
             VALUES (?1, 'w1', ?2)",
            rusqlite::params![view.0, decl],
        )?;
        datei_store_build::ir::driven_grid_read::rebuild_axis(conn, view)?;
        conn.execute(
            "INSERT INTO driven_alignment \
             (view_id, window_id, alignment_id, alignment_idx, kind, type) \
             VALUES (?1, 'win1', 'r0', 0, 'link', NULL)",
            rusqlite::params![view.0],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("seed");

    Fixture { _tmp: tmp, db, view }
}

/// A grid of one empty band — enough for the printer to emit the
/// window, and so the heading row.
fn bare_grid() -> DrivenGridDef {
    DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "line".into(),
            guard: "true".into(),
            default_cell: None,
            cells: vec![DtCellDef { condition: "true".into(), value_json: None, style_json: None }],
        }],
    }
}

impl Fixture {
    /// The heading the reader sees over the one column.
    fn heading(&mut self) -> String {
        let view = self.view;
        let html = self
            .db
            .with_lifecycle_tx(|tx| {
                let mut emitted = HashSet::new();
                let mut ctx = DtRenderCtx {
                    view_id: view,
                    chunk_root: None,
                    params: RequestParams(Arc::new(std::collections::HashMap::new())),
                    realisation: &datei_store_build::processing::substitution::RealisationRender::default(),
                    emitted_ids: &mut emitted,
                    marks: None,
                    links: None,
                    references: None,
                    position: 0,
                    carried_suffix: "",
                };
                render_driven_grid(&datei_web::ReadHandle::new(tx.conn()), &bare_grid(), 0, &mut ctx)
            })
            .expect("paint");

        let head = html
            .split(r#"<span class="datei-driven-col-head" data-column="w1""#)
            .nth(1)
            .unwrap_or_else(|| panic!("a heading for column w1: {html}"));
        let head = &head[head.find('>').expect("tag end") + 1..];
        head[..head.find("</span>").expect("closed")].to_string()
    }

    /// Store a heading generator on the view.
    fn configure(&mut self, generator: &LabelGenerator) {
        let view = self.view;
        let g = generator.clone();
        self.db
            .with_lifecycle_tx(|tx| {
                view_config::set(tx, view, &ViewConfigKey::ViewColumnHeadingGenerator, &g)?;
                Ok::<(), IrError>(())
            })
            .expect("configure");
    }
}

/// A generator naming one element, labelled by its text.
fn by_element(name: &str, occurrence: Occurrence) -> LabelGenerator {
    LabelGenerator {
        inject_at: Default::default(),
        parts: vec![LabelPart::ElementText {
            target: Target::ElementByOccurrence { name: name.to_string(), occurrence },
            regex: None,
        }],
    }
}

// ---- the default, which must render what it renders today ----

#[test]
fn an_unconfigured_view_heads_a_column_with_its_own_abbr() {
    let mut f = seed(r#"<witness xml:id="w1"><abbr>1553</abbr></witness>"#);
    assert_eq!(f.heading(), "1553");
}

/// The subtlest of the five shapes, at the heading a reader sees: a
/// `<bibl>` carrying its own `<abbr>` comes first in document order
/// and must not win.
#[test]
fn the_default_ignores_an_abbr_nested_in_bibl() {
    let mut f = seed(
        r#"<witness xml:id="w1">
             <bibl><abbr>WRONG</abbr></bibl>
             <abbr>right</abbr>
           </witness>"#,
    );
    assert_eq!(f.heading(), "right");
}

#[test]
fn the_default_survives_an_attribute_and_a_namespace_prefix() {
    let mut f = seed(
        r#"<witness xmlns:tei="http://www.tei-c.org/ns/1.0" xml:id="w1">
             <tei:abbr type="siglum">F</tei:abbr>
           </witness>"#,
    );
    assert_eq!(f.heading(), "F");
}

#[test]
fn nested_markup_in_a_heading_contributes_text_not_tags() {
    let mut f = seed(r#"<witness><abbr>Ferrara <hi>1553</hi></abbr></witness>"#);
    let heading = f.heading();
    assert_eq!(heading, "Ferrara 1553");
    assert!(!heading.contains('<'), "no markup leaks: {heading}");
}

// ---- configuration: the point of the change ----

#[test]
fn a_configured_generator_heads_a_column_with_another_element() {
    let mut f = seed(
        r#"<witness xml:id="w1">
             <abbr>1553</abbr>
             <bibl><pubPlace>Ferrara</pubPlace></bibl>
           </witness>"#,
    );
    assert_eq!(f.heading(), "1553", "the default first");

    f.configure(&by_element("pubplace", Occurrence::FirstAtDepth { depth: 2 }));
    assert_eq!(f.heading(), "Ferrara", "then what the view asks for");
}

#[test]
fn a_configured_generator_can_select_by_attribute() {
    let mut f = seed(
        r#"<witness>
             <abbr type="short">F</abbr>
             <abbr type="siglum">Ferrara 1553</abbr>
           </witness>"#,
    );
    f.configure(&by_element(
        "abbr",
        Occurrence::Specific {
            filter: vec![datei_store_build::ir::types::SlotPickerAttribute {
                attr: "type".to_string(),
                op: datei_store_build::ir::types::SlotPickerAttributeOp::Eq,
                value: Some("siglum".to_string()),
            }],
        },
    ));
    assert_eq!(f.heading(), "Ferrara 1553");
}

// ---- never unlabelled ----

#[test]
fn a_declaration_without_the_targeted_element_heads_with_the_id() {
    let mut f = seed(r#"<witness xml:id="w1"><bibl><title>X</title></bibl></witness>"#);
    assert_eq!(f.heading(), "w1", "the column names itself rather than nothing");
}

#[test]
fn an_unparseable_declaration_heads_with_the_id() {
    let mut f = seed("<witness><abbr>unclosed");
    assert_eq!(f.heading(), "w1");
}

/// A generator resolving to whitespace is as empty as one resolving to
/// nothing — neither leaves a blank heading over a column.
#[test]
fn a_generator_resolving_to_blank_heads_with_the_id() {
    let mut f = seed(r#"<witness xml:id="w1"><abbr>   </abbr></witness>"#);
    assert_eq!(f.heading(), "w1");
}

// ---- the upgrade guarantee ----

/// The exact `<witness>` shape `testcorpora/generators/bibles-driving-file.py`
/// writes: the witness's own `<abbr>`, then a `<bibl>` of title,
/// publisher, place, date and shelfmark.
const BIBLES_WITNESS: &str = r#"<witness xml:id="w1553" n="1">
            <abbr>1553</abbr>
            <bibl>
              <title level="m">Biblia</title>
              <publisher>Abraham Usque</publisher>
              <pubPlace>Ferrara</pubPlace>
              <date when="1553">1553</date>
              <idno type="shelfmark">Sig. 4</idno>
            </bibl>
          </witness>"#;

/// The upgrade guarantee: a view that stores no generator heads its
/// columns exactly as it heads them today. Tested on the declaration
/// the bibles corpus actually carries, not a reduced one, so the
/// heading is asserted against every element the real `<bibl>` offers
/// as a rival candidate.
///
/// What tells the default's *rule* apart from document order is
/// `the_default_ignores_an_abbr_nested_in_bibl`: no corpus here writes
/// `<abbr>` after `<bibl>`, so on this declaration the two agree.
#[test]
fn a_view_storing_no_generator_heads_the_bibles_corpus_as_before() {
    let mut f = seed(BIBLES_WITNESS);
    assert_eq!(f.heading(), "1553");
}

/// And the guarantee holds because the generator is *absent*, not
/// because some stored default happens to agree: configuring the
/// default explicitly reaches the same heading.
#[test]
fn storing_the_default_explicitly_changes_no_heading() {
    let mut f = seed(BIBLES_WITNESS);
    let before = f.heading();
    f.configure(&by_element("abbr", Occurrence::FirstAtDepth { depth: 1 }));
    assert_eq!(f.heading(), before);
}
