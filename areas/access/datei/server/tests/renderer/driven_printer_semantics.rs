//! The driven-grid printer's painting semantics
//! (`src/viewer/driven_printer.rs`).
//!
//! Every case here is a rule of the printer's contract:
//!
//! - **never drop a column** — a column with no cell in this window paints empty rather than
//!   shifting the ones after it;
//! - **apples and lemons** — a row aligning a `<div>` with a `<p>` paints without special handling,
//!   and each stays CSS-targetable through its own `tei-{name}`;
//! - **absence is absence** — a declared `#nil`, an unresolved pointer and an undeclared column all
//!   paint the same empty cell;
//! - **grid bindings** — a cell condition can test which column it is painting, and a row condition
//!   naming `node.*` is false.
//!
//! The grid is built by direct IR writes, so the painter is exercised
//! without the driving-file loader or any HTTP surface.

#![allow(clippy::disallowed_methods)]

use std::collections::HashSet;
use std::sync::Arc;

use datei_store_build::ir::driven_grid::{DrivenBandDef, DrivenGridDef};
use datei_store_build::ir::dt_tables::DtCellDef;
use datei_store_build::ir::view_config::ViewConfigKey;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use datei_web::viewer::driven_printer::render_driven_grid;
use datei_web::viewer::dt_printer::{DtRenderCtx, RequestParams};
use tempfile::TempDir;

/// Witness A encodes its unit as a `<div>`; witness B encodes the
/// same unit as a `<p>`. Deliberately different element types: the
/// format takes no position on whether aligned nodes match.
const WIT_A: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<div xml:id="a1" type="verse">alpha one</div>
<div xml:id="a2" type="verse">alpha two</div>
</body></text></TEI>"#;

const WIT_B: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body type="main">
<p xml:id="b1">beta one<seg type="hot"/></p>
</body></text></TEI>"#;

struct Fixture {
    _tmp: TempDir,
    db: IrDb,
    view: ViewId,
}

/// One window over three columns. `wA` and `wB` resolve to real
/// nodes of different element types; `wC` is on the axis (declared by
/// a second window) but absent here.
fn seed() -> Fixture {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open");

    for (path, xml) in [("a.xml", WIT_A), ("b.xml", WIT_B)] {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
    }
    let view = db.ensure_view("driven").expect("view");

    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        let node_of = |xml_id: &str| -> Result<i64, IrError> {
            Ok(
                conn.query_row("SELECT id FROM nodes WHERE xml_id = ?1", rusqlite::params![xml_id], |r| {
                    r.get(0)
                })?,
            )
        };

        for (wid, idx) in [("win1", 0), ("win2", 1)] {
            conn.execute(
                "INSERT INTO driven_window (view_id, window_id, window_idx, label) \
                 VALUES (?1, ?2, ?3, NULL)",
                rusqlite::params![view.0, wid, idx],
            )?;
        }
        // win1 declares wA+wB; win2 declares wA+wC. The union axis is
        // therefore wA, wB, wC — and win1 has no wC cell.
        for (wid, cols) in [("win1", vec!["wA", "wB"]), ("win2", vec!["wA", "wC"])] {
            for (i, col) in cols.iter().enumerate() {
                conn.execute(
                    "INSERT INTO driven_column (view_id, window_id, col_id, sort_index) \
                     VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![view.0, wid, col, i as i64],
                )?;
            }
        }

        // `driven_axis` is derived from the `driven_column` rows above, and
        // nothing rebuilds it lazily — a fixture that writes those rows
        // by hand rebuilds the axis by hand too.
        datei_store_build::ir::driven_grid_read::rebuild_axis(conn, view)?;

        // The alignments themselves. `read_window` enumerates these —
        // the loader writes one before any of its cells — so a fixture
        // that hand-writes cells writes their alignments too.
        for (alignment_id, alignment_idx) in [("r0", 0), ("r1", 1)] {
            conn.execute(
                "INSERT INTO driven_alignment \
                 (view_id, window_id, alignment_id, alignment_idx, kind, type) \
                 VALUES (?1, 'win1', ?2, ?3, 'link', NULL)",
                rusqlite::params![view.0, alignment_id, alignment_idx],
            )?;
        }

        // win1 row 0: a <div> aligned with a <p>.
        for (col_idx, xml_id) in [(0, "a1"), (1, "b1")] {
            conn.execute(
                "INSERT INTO driven_cell (view_id, window_id, alignment_id, alignment_idx, \
                 col_idx, pointer_text, node_id) VALUES (?1, 'win1', 'r0', 0, ?2, ?3, ?4)",
                rusqlite::params![view.0, col_idx, format!("x.xml#{xml_id}"), node_of(xml_id)?],
            )?;
        }
        // win1 row 1: wA resolves, wB is a declared absence (#nil →
        // node_id NULL, unresolved_reason NULL).
        conn.execute(
            "INSERT INTO driven_cell (view_id, window_id, alignment_id, alignment_idx, \
             col_idx, pointer_text, node_id) VALUES (?1, 'win1', 'r1', 1, 0, 'x.xml#a2', ?2)",
            rusqlite::params![view.0, node_of("a2")?],
        )?;
        conn.execute(
            "INSERT INTO driven_cell (view_id, window_id, alignment_id, alignment_idx, \
             col_idx, pointer_text) VALUES (?1, 'win1', 'r1', 1, 1, '#nil')",
            rusqlite::params![view.0],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("seed grid");

    Fixture { _tmp: tmp, db, view }
}

impl Fixture {
    fn paint(&mut self, def: &DrivenGridDef) -> String {
        self.paint_at(def, 0)
    }

    fn paint_at(&mut self, def: &DrivenGridDef, position: usize) -> String {
        self.paint_with_params(def, position, &[])
    }

    fn paint_with_params(&mut self, def: &DrivenGridDef, position: usize, query: &[(&str, &str)]) -> String {
        let params: std::collections::HashMap<String, String> =
            query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let view = self.view;
        let def = def.clone();
        self.db
            .with_lifecycle_tx(|tx| {
                let mut emitted = HashSet::new();
                let mut ctx = DtRenderCtx {
                    view_id: view,
                    chunk_root: None,
                    params: RequestParams(Arc::new(params.clone())),
                    realisation: &datei_store_build::processing::substitution::RealisationRender::default(),
                    emitted_ids: &mut emitted,
                    marks: None,
                    links: None,
                    references: None,
                    position,
                    carried_suffix: "",
                };
                render_driven_grid(&datei_web::ReadHandle::new(tx.conn()), &def, position, &mut ctx)
            })
            .expect("paint")
    }

    fn set_per_window_axis(&mut self) {
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| {
                datei_store_build::ir::view_config::set::<String>(
                    tx,
                    view,
                    &ViewConfigKey::ViewColumnAxis,
                    &"per_window".to_string(),
                )
            })
            .expect("set per_window");
    }
}

/// The alignment of every painted band, in paint order. The markup is
/// column-major, so every column repeats the full sequence; the first
/// column is read.
fn painted_rows(html: &str) -> Vec<&str> {
    let Some(first) = html.split(r#"<div class="datei-driven-col""#).nth(1) else {
        return Vec::new();
    };
    first
        .split(r#"data-alignment=""#)
        .skip(1)
        .map(|rest| &rest[..rest.find('"').expect("closing quote")])
        .collect()
}

/// One alignment's cells as `(column, content)`, in axis order. A
/// cell's content runs to the next cell or the end of its column —
/// `</div>` closes only a `datei-driven-col`, since a painted element closes
/// as `</tei-…>`.
fn row_cells<'a>(html: &'a str, alignment: &str) -> Vec<(&'a str, &'a str)> {
    let marker = format!(r#"data-alignment="{alignment}" data-column=""#);
    html.match_indices(&marker)
        .map(|(i, m)| {
            let rest = &html[i + m.len()..];
            let col_end = rest.find('"').expect("closing quote");
            let body = &rest[col_end + 2..];
            let end = [body.find(r#"<span class="datei-driven-cell"#), body.find("</div>")]
                .into_iter()
                .flatten()
                .min()
                .unwrap_or(body.len());
            let content = &body[..end];
            (&rest[..col_end], content.strip_suffix("</span>").unwrap_or(content))
        })
        .collect()
}

/// A grid whose one row paints the node in every column.
fn node_grid() -> DrivenGridDef {
    let node_cell = || DtCellDef {
        condition: "true".into(),
        value_json: Some(r#"[{"type":"node"}]"#.into()),
        style_json: None,
    };
    DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "line".into(),
            guard: "true".into(),
            default_cell: None,
            // Three cells: one per column of the union axis.
            cells: vec![node_cell(), node_cell(), node_cell()],
        }],
    }
}

/// A `<div>` aligned with a `<p>` paints with no
/// special handling, and each keeps its own `tei-{name}` so CSS can
/// target them separately.
#[test]
fn a_div_aligned_with_a_p_paints_and_stays_targetable() {
    let mut f = seed();
    let html = f.paint(&node_grid());

    assert!(html.contains("alpha one"), "the div's text: {html}");
    assert!(html.contains("beta one"), "the p's text: {html}");
    assert!(
        html.contains("<tei-div") && html.contains("<tei-p"),
        "each element keeps its own tag, so CSS targets them \
         separately without the format doing anything: {html}"
    );
}

fn durable_id_of(f: &mut Fixture, xml_id: &str) -> String {
    f.db.with_lifecycle_tx(|tx| {
        Ok(tx
            .conn()
            .query_row("SELECT durable_id FROM nodes WHERE xml_id = ?1", [xml_id], |r| {
                r.get::<_, String>(0)
            })?)
    })
    .expect("durable id")
}

#[test]
fn a_durable_id_part_paints_the_cell_nodes_durable_id() {
    let mut f = seed();
    let cell = || DtCellDef {
        condition: "true".into(),
        value_json: Some(r#"[{"type":"durable_id"}]"#.into()),
        style_json: None,
    };
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "line".into(),
            guard: "true".into(),
            default_cell: None,
            cells: vec![cell(), cell(), cell()],
        }],
    };
    let id = durable_id_of(&mut f, "a1");
    let html = f.paint(&def);
    assert!(html.contains(&format!(">{id}</span>")), "the cell node's durable id: {html}");
}

#[test]
fn a_band_cell_link_can_point_at_the_cell_nodes_durable_id() {
    let mut f = seed();
    let cell = || {
        DtCellDef {
        condition: "true".into(),
        value_json: Some(
            r##"[{"type":"link","href":[{"type":"text","value":"#"},{"type":"durable_id"}],"text":[{"type":"text","value":"go"}]}]"##
                .into(),
        ),
        style_json: None,
    }
    };
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "line".into(),
            guard: "true".into(),
            default_cell: None,
            cells: vec![cell(), cell(), cell()],
        }],
    };
    let id = durable_id_of(&mut f, "a1");
    let html = f.paint(&def);
    assert!(
        html.contains(&format!(r##"<a href="#{id}">go</a>"##)),
        "the link points at the cell node: {html}"
    );
}

/// A driven view's units are windows, not nodes: a unit link in a band
/// cell prints no anchor, only the link's text.
#[test]
fn a_unit_link_in_a_band_cell_paints_no_anchor() {
    let mut f = seed();
    let cell = || DtCellDef {
        condition: "true".into(),
        value_json: Some(
            r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"text","value":"go"}]}]"#.into(),
        ),
        style_json: None,
    };
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "line".into(),
            guard: "true".into(),
            default_cell: None,
            cells: vec![cell(), cell(), cell()],
        }],
    };
    let html = f.paint(&def);
    assert!(html.contains("<datei-link>go</datei-link>"), "{html}");
    assert!(!html.contains("<a "), "{html}");
}

/// A column the window does not declare is rendered as an
/// empty cell, never dropped — otherwise the axis stops lining up.
#[test]
fn a_column_with_no_cell_is_rendered_empty_not_dropped() {
    let mut f = seed();
    let html = f.paint(&node_grid());

    let columns: Vec<&str> = row_cells(&html, "r0").iter().map(|(c, _)| *c).collect();
    assert_eq!(
        columns,
        vec!["wA", "wB", "wC"],
        "every column of the union axis gets a cell, including wC \
         which this window never declares — still addressable: {html}"
    );
}

/// Column-major: one `datei-driven-col` per column, each holding only
/// its own column's cells, in alignment order. A column is one
/// contiguous run, so whether the columns line up row by row or flow
/// independently is left to the stylesheet.
#[test]
fn each_column_is_one_contiguous_run_in_alignment_order() {
    let mut f = seed();
    let html = f.paint(&node_grid());

    let columns: Vec<&str> = html.split(r#"<div class="datei-driven-col" data-column=""#).skip(1).collect();
    assert_eq!(columns.len(), 3, "one run per column: {html}");
    for (run, id) in columns.iter().zip(["wA", "wB", "wC"]) {
        assert!(
            run.starts_with(&format!(r#"{id}" style="--datei-driven-col: "#)),
            "column order: {html}"
        );
        let run = &run[..run.find("</div>").expect("column closes")];
        let cells: Vec<(&str, &str)> = run
            .split(r#"data-alignment=""#)
            .skip(1)
            .map(|rest| {
                let (alignment, rest) = rest.split_once('"').expect("alignment");
                let column = rest
                    .split_once(r#"data-column=""#)
                    .and_then(|(_, r)| r.split_once('"'))
                    .expect("column")
                    .0;
                (alignment, column)
            })
            .collect();
        assert_eq!(
            cells,
            vec![("r0", id), ("r1", id)],
            "column {id} holds its own cells, every row, in order: {html}"
        );
    }
}

/// A declared absence and an undeclared column are indistinguishable
/// to the reader: both are an empty, present, stylable cell.
#[test]
fn a_declared_absence_paints_the_same_empty_cell_as_an_undeclared_column() {
    let mut f = seed();
    let html = f.paint(&node_grid());

    let row1 = row_cells(&html, "r1");
    assert!(row1[0].1.contains("alpha two"), "wA resolved: {html}");
    // wB is `#nil`, wC is undeclared — both empty.
    assert_eq!(&row1[1..], &[("wB", ""), ("wC", "")], "both must be present and empty: {html}");
}

/// A cell condition can test which column it paints.
#[test]
fn a_cell_condition_can_select_by_column() {
    let mut f = seed();
    let mut def = node_grid();
    // Only the first column paints its node.
    def.bands[0].cells[1].condition = r#"column.id == "wA""#.into();

    let html = f.paint(&def);
    assert!(html.contains("alpha one"), "wA still paints: {html}");
    assert!(
        !html.contains("beta one"),
        "wB's guard is false, so its content is suppressed: {html}"
    );
    assert!(
        html.contains(r#"data-column="wB""#),
        "but the cell itself is still emitted — a false guard \
         suppresses content, never the column: {html}"
    );
}

/// A band cell condition reads the relatives of its node: only the
/// node with a matching descendant or ancestor paints.
#[test]
fn a_cell_condition_can_select_by_the_nodes_relatives() {
    for condition in [
        r#"hasDescendant("node", "seg", "type", "hot")"#,
        r#"hasAncestor("node", "body", "type", "main")"#,
    ] {
        let mut f = seed();
        let mut def = node_grid();
        def.bands[0].cells[0].condition = condition.into();
        def.bands[0].cells[1].condition = condition.into();

        let html = f.paint(&def);
        assert!(html.contains("beta one"), "{condition}: wB paints: {html}");
        assert!(!html.contains("alpha one"), "{condition}: wA has no such relative: {html}");
    }
}

/// A cell condition can also test its row and window, not
/// only its column.
#[test]
fn a_cell_condition_can_select_by_row_and_window() {
    let mut f = seed();
    let mut def = node_grid();
    def.bands[0].cells[0].condition = r#"alignment.id == "r1" && window.id == "win1""#.into();

    let html = f.paint(&def);
    assert!(!html.contains("alpha one"), "row r0's wA cell is guarded out: {html}");
    assert!(html.contains("alpha two"), "row r1's wA cell paints: {html}");
}

/// A row condition has no single node, so `node.*` reads
/// false there — while the row's own bindings still work.
#[test]
fn a_row_condition_naming_node_is_false_but_row_bindings_hold() {
    let mut f = seed();

    let mut by_node = node_grid();
    by_node.bands[0].guard = r#"node.name == "div""#.into();
    assert_eq!(
        painted_rows(&f.paint(&by_node)).len(),
        0,
        "a row spans every column, so there is no node to name"
    );

    let mut by_row = node_grid();
    by_row.bands[0].guard = "alignment.index == 1".into();
    let html = f.paint(&by_row);
    assert_eq!(
        painted_rows(&html),
        vec!["r1"],
        "the row's own position is bound and selects exactly one row"
    );
    assert!(html.contains("alpha two"), "and it is the second: {html}");
}

/// A position with no window renders empty rather than erroring.
#[test]
fn a_position_past_the_last_window_paints_nothing() {
    let mut f = seed();
    let view = f.view;
    let def = node_grid();
    let html =
        f.db.with_lifecycle_tx(|tx| {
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
                position: 99,
                carried_suffix: "",
            };
            render_driven_grid(&datei_web::ReadHandle::new(tx.conn()), &def, 99, &mut ctx)
        })
        .expect("paint");
    assert_eq!(html, "");
}

/// The axis length is the driving file's, so most columns of most
/// rows are unconfigured. A row's `default_cell` is what they paint —
/// "this row treats every witness alike" — rather than each needing
/// its own entry.
#[test]
fn an_unconfigured_column_paints_the_rows_default() {
    let mut f = seed();
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "line".into(),
            guard: "true".into(),
            // No per-column entries at all: every column defaults.
            cells: vec![],
            default_cell: Some(DtCellDef {
                condition: "true".into(),
                value_json: Some(r#"[{"type":"node"}]"#.into()),
                style_json: None,
            }),
        }],
    };

    let html = f.paint(&def);
    assert!(
        html.contains("alpha one") && html.contains("beta one"),
        "both witnesses paint from one definition: {html}"
    );
}

/// A per-column entry still wins over the default, so a row can treat
/// one witness differently without respecifying the rest.
#[test]
fn a_named_column_overrides_the_default() {
    let mut f = seed();
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "line".into(),
            guard: "true".into(),
            // Column 0 named explicitly, and guarded off.
            cells: vec![DtCellDef {
                condition: "false".into(),
                value_json: Some(r#"[{"type":"node"}]"#.into()),
                style_json: None,
            }],
            default_cell: Some(DtCellDef {
                condition: "true".into(),
                value_json: Some(r#"[{"type":"node"}]"#.into()),
                style_json: None,
            }),
        }],
    };

    let html = f.paint(&def);
    assert!(!html.contains("alpha one"), "column 0's own entry guards it out: {html}");
    assert!(html.contains("beta one"), "column 1 still takes the default: {html}");
}

/// No default and no entry: the row paints only what it names. A row
/// that wants one column and blanks elsewhere must still be
/// expressible.
#[test]
fn without_a_default_an_unconfigured_column_stays_blank() {
    let mut f = seed();
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "line".into(),
            guard: "true".into(),
            cells: vec![DtCellDef {
                condition: "true".into(),
                value_json: Some(r#"[{"type":"node"}]"#.into()),
                style_json: None,
            }],
            default_cell: None,
        }],
    };

    let html = f.paint(&def);
    assert!(html.contains("alpha one"), "the named column paints");
    assert!(
        !html.contains("beta one"),
        "the unnamed one does not, with no default to fall back to: {html}"
    );
    // Still emitted, though — a blank cell, not a missing column.
    assert!(html.contains(r#"data-column="wB""#));
}

/// A definition with more cells than the axis has columns: the extra
/// entries are inert, not an error, and painting stops at the axis.
///
/// This is what a re-load that narrows the axis leaves behind — the
/// generator dropped a witness, and the cell configured for it has no
/// column any more. Keeping the entry is deliberate: a later re-load
/// that restores the column restores its configuration with it, which
/// discarding on save could not.
#[test]
fn a_cell_configured_for_a_column_the_axis_no_longer_has_is_inert() {
    let mut f = seed();
    let cell = || DtCellDef {
        condition: "true".into(),
        value_json: Some(r#"[{"type":"node"}]"#.into()),
        style_json: None,
    };
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "line".into(),
            guard: "true".into(),
            default_cell: None,
            // Ten entries against a three-column axis.
            cells: (0..10).map(|_| cell()).collect(),
        }],
    };

    let html = f.paint(&def);
    assert_eq!(
        row_cells(&html, "r0").len(),
        3,
        "the axis decides how many cells paint, not the definition: {html}"
    );
}

// ---------------------------------------------------------------------------
// Band definitions selecting which alignments they paint
// ---------------------------------------------------------------------------

/// A window with two kinds of alignment: a typed header and typed
/// verses. Witness A encodes its header as `<head>`, witness B as a
/// plain `<p>` — the heterogeneity a real corpus forces.
fn seed_typed() -> Fixture {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open");
    let mut ids = Vec::new();
    for (path, xml) in [
        (
            "a.xml",
            r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<head xml:id="h1">GENESIS</head><ab xml:id="v1">alpha one</ab></body></text></TEI>"#,
        ),
        (
            "b.xml",
            r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p xml:id="h1">THE FIRST BOOKE</p><ab xml:id="v1">beta one</ab></body></text></TEI>"#,
        ),
    ] {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
        ids.push(sf);
    }
    let view = db.ensure_view("driven").expect("view");
    // Without the binding every pointer reads `file_not_bound` and
    // the bands paint empty — the guards would still fire, which is
    // exactly the silent failure worth avoiding in a fixture.
    for sf in ids {
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
    }
    const DRIVING: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:id="d">
  <teiHeader><fileDesc>
    <titleStmt><title>D</title></titleStmt>
    <sourceDesc><listWit>
      <witness xml:id="wA"><abbr>A</abbr></witness>
      <witness xml:id="wB"><abbr>B</abbr></witness>
    </listWit></sourceDesc>
  </fileDesc></teiHeader>
  <standOff>
    <linkGrp type="alignment" xml:id="win1" domains="#wA #wB">
      <link xml:id="a.head" type="header" target="a.xml#h1 b.xml#h1"/>
      <link xml:id="a.v1"   type="verse"  target="a.xml#v1 b.xml#v1"/>
    </linkGrp>
  </standOff>
</TEI>"##;
    db.with_lifecycle_tx(|tx| datei_store_build::ir::driving_file::load(tx.conn(), view, "d.xml", DRIVING))
        .expect("load");
    Fixture { _tmp: tmp, db, view }
}

fn node_cell_def() -> DtCellDef {
    DtCellDef {
        condition: "true".into(),
        value_json: Some(r#"[{"type":"node"}]"#.into()),
        style_json: None,
    }
}

/// The point of the whole phase: two band definitions, each painting
/// one kind of alignment. Without a guard that can see the
/// alignment, both would paint both.
#[test]
fn two_band_definitions_paint_different_alignments() {
    let mut f = seed_typed();
    let def = DrivenGridDef {
        bands: vec![
            DrivenBandDef {
                name: "title".into(),
                guard: r#"alignment.type == "header""#.into(),
                default_cell: Some(node_cell_def()),
                cells: vec![],
            },
            DrivenBandDef {
                name: "verse".into(),
                guard: r#"alignment.type == "verse""#.into(),
                default_cell: Some(node_cell_def()),
                cells: vec![],
            },
        ],
    };

    let html = f.paint(&def);
    // Two alignments × two definitions would be four bands if the
    // guards did nothing; each fires once.
    assert_eq!(painted_rows(&html).len(), 2, "one band per alignment, not the product: {html}");
    // And each fired the right definition.
    assert!(
        html.contains(r#"datei-driven-band-title datei-driven-cell-title-1" data-alignment="a.head""#),
        "the header alignment fired the title definition: {html}"
    );
    assert!(html.contains("GENESIS") && html.contains("alpha one"));
}

/// Heterogeneity inside one alignment: A encodes `<head>`, B a
/// plain `<p>`. A guard naming either column catches it.
#[test]
fn a_guard_catches_a_header_only_some_witnesses_encode_as_head() {
    let mut f = seed_typed();
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            name: "title".into(),
            // Deliberately not using the declared type: this is the
            // untyped-file escape hatch, exercised against a file
            // whose witnesses disagree about the encoding.
            guard: r#"colName("wA") == "head" || colName("wB") == "head""#.into(),
            default_cell: Some(node_cell_def()),
            cells: vec![],
        }],
    };

    let html = f.paint(&def);
    assert_eq!(
        painted_rows(&html).len(),
        1,
        "only the header alignment matches, though only A encodes <head>: {html}"
    );
    assert!(html.contains("GENESIS"));
    assert!(
        !html.contains("alpha one"),
        "the verse alignment holds <ab> in both columns and must not fire"
    );
}

/// Several band definitions may fire on one alignment — a label band
/// above a text band is two definitions guarded the same way.
#[test]
fn one_alignment_may_fire_several_bands() {
    let mut f = seed_typed();
    let def = DrivenGridDef {
        bands: vec![
            DrivenBandDef {
                name: "label".into(),
                guard: r#"alignment.type == "verse""#.into(),
                default_cell: Some(DtCellDef {
                    condition: "true".into(),
                    value_json: Some(r#"[{"type":"text","value":"v."}]"#.into()),
                    style_json: None,
                }),
                cells: vec![],
            },
            DrivenBandDef {
                name: "text".into(),
                guard: r#"alignment.type == "verse""#.into(),
                default_cell: Some(node_cell_def()),
                cells: vec![],
            },
        ],
    };

    let html = f.paint(&def);
    assert_eq!(
        painted_rows(&html).len(),
        2,
        "one alignment, two bands — deliberate, and in definition order: {html}"
    );
    assert!(html.contains("datei-driven-band-label") && html.contains("datei-driven-band-text"));
    assert!(html.contains("alpha one"), "the text band still paints");
}

/// A file-driven grid is unreadable without column headings: the columns are
/// witnesses, and which is which is not recoverable from the text.
#[test]
fn every_column_gets_a_heading() {
    let mut f = seed();
    let html = f.paint(&node_grid());

    let heads: Vec<&str> = html
        .match_indices(r#"class="datei-driven-col-head" data-column=""#)
        .map(|(i, m)| {
            let rest = &html[i + m.len()..];
            &rest[..rest.find('"').expect("closing quote")]
        })
        .collect();
    assert_eq!(
        heads,
        vec!["wA", "wB", "wC"],
        "one heading per column, in axis order — including a column \
         this window declares no cell for"
    );
}

/// The heading belongs to the window's columns, not to an
/// alignment: it is emitted once for the window, not once per band.
#[test]
fn the_heading_row_is_emitted_once_per_window() {
    let mut f = seed();
    let html = f.paint(&node_grid());
    assert_eq!(html.matches(r#"class="datei-driven-head""#).count(), 1);
    assert!(painted_rows(&html).len() > 1, "while the bands themselves repeat");
}

/// A column whose witness declares no `<abbr>` still names itself —
/// falling back to the id beats an unlabelled column.
#[test]
fn a_column_without_an_abbr_falls_back_to_its_id() {
    let mut f = seed();
    let html = f.paint(&node_grid());
    assert!(html.contains(r#"data-column="wA">wA</span>"#), "{html}");
}

/// The label is the witness's own `<abbr>`, so a regenerated driving
/// file carries through with no configuration edit.
#[test]
fn a_declared_abbr_is_the_heading() {
    let mut f = seed();
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        tx.conn().execute(
            "INSERT INTO driven_column_meta (view_id, col_id, decl_json) \
             VALUES (?1, 'wA', '<witness xml:id=\"wA\"><abbr>Ferrara 1553</abbr></witness>')",
            rusqlite::params![view.0],
        )?;
        Ok::<(), IrError>(())
    })
    .expect("meta");

    let html = f.paint(&node_grid());
    assert!(html.contains(r#"data-column="wA">Ferrara 1553</span>"#), "{html}");
}

fn attr_values<'a>(html: &'a str, prefix: &str) -> Vec<&'a str> {
    html.match_indices(prefix)
        .map(|(i, m)| {
            let rest = &html[i + m.len()..];
            &rest[..rest.find('"').expect("closing quote")]
        })
        .collect()
}

/// Under a per-window column axis, the heading row is the window's own
/// columns, not the view's union — even for a window with no alignments
/// (win2 has none in the fixture).
#[test]
fn per_window_headings_match_the_columns_the_window_declares() {
    let mut f = seed();
    f.set_per_window_axis();
    let html = f.paint_at(&node_grid(), 1);

    let heads = attr_values(&html, r#"class="datei-driven-col-head" data-column=""#);
    let body = attr_values(&html, r#"<div class="datei-driven-col" data-column=""#);
    assert_eq!(heads, vec!["wA", "wC"], "{html}");
    assert_eq!(body, vec!["wA", "wC"], "{html}");
    assert!(!html.contains("data-alignment="), "no alignments: {html}");
    assert_eq!(html.matches(r#"class="datei-driven-head""#).count(), 1, "{html}");
    assert!(html.contains("--datei-driven-columns: 2"), "{html}");
}

/// The root states how many columns are visible.
#[test]
fn the_root_states_how_many_columns_are_visible() {
    let mut f = seed();
    let html = f.paint(&node_grid());
    assert!(html.contains("--datei-driven-columns: 3"), "{html}");
}

fn heads_and_columns(html: &str) -> (Vec<&str>, Vec<&str>) {
    (
        attr_values(html, r#"class="datei-driven-col-head" data-column=""#),
        attr_values(html, r#"<div class="datei-driven-col" data-column=""#),
    )
}

/// Each tag opened by `prefix` as `(column id, attributes after the id)`.
fn tags_after<'a>(html: &'a str, prefix: &str) -> Vec<(&'a str, &'a str)> {
    html.match_indices(prefix)
        .map(|(i, m)| {
            let rest = &html[i + m.len()..];
            let (id, rest) = rest.split_once('"').expect("closing quote");
            (id, &rest[..rest.find('>').expect("tag end")])
        })
        .collect()
}

/// `(heading ids hidden, column ids hidden)` of a painted window.
fn hidden_heads_and_columns(html: &str) -> (Vec<&str>, Vec<&str>) {
    let hidden = |prefix| {
        tags_after(html, prefix)
            .into_iter()
            .filter(|(_, tail)| tail.contains(" hidden"))
            .map(|(id, _)| id)
            .collect()
    };
    (
        hidden(r#"class="datei-driven-col-head" data-column=""#),
        hidden(r#"<div class="datei-driven-col" data-column=""#),
    )
}

/// Every `datei-driven-col` as `(column id, --datei-driven-col rank)`; a hidden one
/// has no rank.
fn column_ranks(html: &str) -> Vec<(&str, Option<u32>)> {
    tags_after(html, r#"<div class="datei-driven-col" data-column=""#)
        .into_iter()
        .map(|(id, tail)| {
            let rank = tail
                .split_once("--datei-driven-col: ")
                .map(|(_, r)| r.trim_end_matches('"').parse().expect("rank is an integer"));
            (id, rank)
        })
        .collect()
}

#[test]
fn a_hidden_witness_keeps_its_heading_and_column_marked_hidden() {
    let mut f = seed();
    let html = f.paint_with_params(&node_grid(), 0, &[("hide", "wB")]);
    let (heads, cols) = heads_and_columns(&html);
    assert_eq!(heads, vec!["wA", "wB", "wC"], "{html}");
    assert_eq!(cols, vec!["wA", "wB", "wC"], "{html}");
    let (hidden_heads, hidden_cols) = hidden_heads_and_columns(&html);
    assert_eq!(hidden_heads, vec!["wB"], "{html}");
    assert_eq!(hidden_cols, vec!["wB"], "{html}");
    assert!(
        html.contains(r#"<span class="datei-driven-col-head" data-column="wB" hidden>wB</span>"#),
        "{html}"
    );
    assert!(html.contains("--datei-driven-columns: 2"), "{html}");
    assert!(html.contains("beta one"), "the hidden column is painted: {html}");
}

/// Ranks count the visible columns only: hiding the middle of three
/// leaves ranks 1 and 2 on the outer columns and none on the hidden one.
#[test]
fn visible_columns_carry_their_rank_among_the_visible_and_hidden_ones_none() {
    let mut f = seed();
    let plain = f.paint(&node_grid());
    assert_eq!(
        column_ranks(&plain),
        vec![("wA", Some(1)), ("wB", Some(2)), ("wC", Some(3))],
        "{plain}"
    );

    let html = f.paint_with_params(&node_grid(), 0, &[("hide", "wB")]);
    assert_eq!(
        column_ranks(&html),
        vec![("wA", Some(1)), ("wB", None), ("wC", Some(2))],
        "{html}"
    );
    assert!(
        html.contains(r#"<div class="datei-driven-col" data-column="wB" hidden>"#),
        "{html}"
    );
}

#[test]
fn an_unknown_hide_id_is_inert_and_repeats_and_empties_are_dropped() {
    let mut f = seed();
    let plain = f.paint(&node_grid());
    let unknown = f.paint_with_params(&node_grid(), 0, &[("hide", "wZ")]);
    assert_eq!(unknown, plain);
    assert_eq!(hidden_heads_and_columns(&unknown), (vec![], vec![]));

    let single = f.paint_with_params(&node_grid(), 0, &[("hide", "wB")]);
    let noisy = f.paint_with_params(&node_grid(), 0, &[("hide", "wB,,wB")]);
    assert_eq!(noisy, single);
}

#[test]
fn hiding_every_column_keeps_the_heading_row_and_hides_every_heading_and_column() {
    let mut f = seed();
    let html = f.paint_with_params(&node_grid(), 0, &[("hide", "wA,wB,wC")]);
    assert_eq!(html.matches(r#"class="datei-driven-head""#).count(), 1, "{html}");
    let (heads, cols) = heads_and_columns(&html);
    assert_eq!(heads, vec!["wA", "wB", "wC"], "{html}");
    assert_eq!(cols, vec!["wA", "wB", "wC"], "{html}");
    let (hidden_heads, hidden_cols) = hidden_heads_and_columns(&html);
    assert_eq!(hidden_heads, heads, "{html}");
    assert_eq!(hidden_cols, cols, "{html}");
    assert!(column_ranks(&html).iter().all(|(_, r)| r.is_none()), "{html}");
    assert!(html.contains("--datei-driven-columns: 0"), "{html}");
}

#[test]
fn hiding_applies_to_the_columns_a_per_window_window_declares() {
    let mut f = seed();
    f.set_per_window_axis();

    let html = f.paint_with_params(&node_grid(), 1, &[("hide", "wB")]);
    let (heads, cols) = heads_and_columns(&html);
    assert_eq!(heads, vec!["wA", "wC"], "{html}");
    assert_eq!(cols, vec!["wA", "wC"], "{html}");
    assert_eq!(hidden_heads_and_columns(&html), (vec![], vec![]), "{html}");
    assert!(html.contains("--datei-driven-columns: 2"), "{html}");

    let html = f.paint_with_params(&node_grid(), 1, &[("hide", "wC")]);
    let (heads, cols) = heads_and_columns(&html);
    assert_eq!(heads, vec!["wA", "wC"], "{html}");
    assert_eq!(cols, heads, "{html}");
    assert_eq!(hidden_heads_and_columns(&html), (vec!["wC"], vec!["wC"]), "{html}");
    assert_eq!(column_ranks(&html), vec![("wA", Some(1)), ("wC", None)], "{html}");
    assert!(html.contains("--datei-driven-columns: 1"), "{html}");
}

#[test]
fn a_guard_naming_a_hidden_witness_still_evaluates_and_axis_classes_hold() {
    let mut f = seed();
    let def = DrivenGridDef {
        bands: vec![DrivenBandDef {
            guard: r#"colName("wB") == "p""#.into(),
            ..node_grid().bands.remove(0)
        }],
    };
    let plain = f.paint(&def);
    let hidden = f.paint_with_params(&def, 0, &[("hide", "wB")]);
    assert_eq!(painted_rows(&plain), vec!["r0"], "{plain}");
    assert_eq!(painted_rows(&hidden), painted_rows(&plain), "{hidden}");
    for axis_class in [
        "datei-driven-cell-line-1",
        "datei-driven-cell-line-2",
        "datei-driven-cell-line-3",
    ] {
        assert!(hidden.contains(axis_class), "{axis_class}: {hidden}");
    }
    assert_eq!(hidden_heads_and_columns(&hidden).1, vec!["wB"], "{hidden}");
}

#[test]
fn the_hide_value_is_never_echoed() {
    let mut f = seed();
    let html = f.paint_with_params(&node_grid(), 0, &[("hide", "<script>")]);
    assert!(!html.contains("<script>"), "{html}");
}
