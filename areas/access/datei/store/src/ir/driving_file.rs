//! Driving-file loader — TEI Guidelines §17.5 alignment model.
//!
//! A driving file is a declared TEI artefact that states which nodes to
//! assemble into a fixed structure: which of them align across sources,
//! which stand alone, in what order, under what labels. Parallel
//! witnesses are the shape that names most of the vocabulary here, and
//! the one the corpora exercise, but nothing in the format is specific
//! to it.
//!
//! It is not display content and is not stored in `nodes`; it is
//! parsed here and loaded into its own `driven_*` tables (`ir::schema`).
//!
//! Format:
//!
//! ```xml
//! <teiHeader>
//!   <sourceDesc>
//!     <listWit>
//!       <witness xml:id="w1553">…</witness>
//!     </listWit>
//!   </sourceDesc>
//! </teiHeader>
//! …
//! <standOff>
//!   <seg><anchor xml:id="nil"/></seg>
//!   <linkGrp type="alignment" xml:id="GEN.1" n="Genesis 1"
//!            domains="#w1553 #w1611">
//!     <ptr xml:id="GEN.1.hdr" type="header" target="1553.xml#GEN.1.hdr"/>
//!     <link xml:id="GEN.1.1" target="1553.xml#GEN.1.1 1611.xml#GEN.1.1"/>
//!   </linkGrp>
//! </standOff>
//! ```
//!
//! A `<linkGrp>` holds two kinds of declaration. A `<link>` says N
//! nodes *correspond*, and the one contract the format makes is its:
//! the position of a `@target` entry matters, 1:1 with the
//! `<linkGrp>`'s `@domains`. [`load`] enforces that at load time by
//! rejecting any `<link>` whose target count does not match its
//! `<linkGrp>`'s domain count.
//!
//! A `<ptr>` *assembles* one node instead — a shared header, a note,
//! metadata standing for every column at once. It corresponds to
//! nothing, so it is not positional and has no arity to check.
//! `driven_alignment.kind` records which of the two declared each one.
//!
//! `<standOff>` frames the sample above because that is where a
//! generator puts its windows, but [`load`] searches the whole document
//! for `<linkGrp>`: the wrapper is convention, not a requirement.
//!
//! Parsed with **roxmltree**, not `quick_xml`: a driving file is small
//! and loading it needs random access across `<listWit>` and
//! `<standOff>` (the same reason `crate::odd::parser` uses roxmltree
//! for ODD files).
//!
//! This module does not itself resolve `driven_cell.pointer_text` into
//! `nodes.id`. [`load`] calls
//! [`super::driving_file_resolve::resolve`] once loading finishes, so
//! every cell carries a fresh `node_id` / `unresolved_reason` by the
//! time `load` returns — but the resolve pass lives in its own module
//! (`driving_file_resolve.rs`) because it re-runs independently
//! whenever the corpus changes underneath an already-loaded driving
//! file (see that module's doc for why re-resolution must be
//! idempotent and order-independent of load).

pub use datei_core::ir::driving_file::*;
use rusqlite::{params, Connection};

use super::error::IrError;
use super::types::ViewId;

/// The skips recorded by the view's last driving-file load, in
/// document order.
///
/// Empty for a view whose file loaded cleanly *and* for one with no
/// driving file at all — the caller already knows which from
/// [`get_registry`], so this does not distinguish them.
pub fn get_skips(conn: &Connection, view_id: ViewId) -> Result<Vec<SkippedConstruct>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT element, window_id, reason FROM driving_file_skip \
         WHERE view_id = ?1 ORDER BY seq",
    )?;
    let rows = stmt.query_map(params![view_id.0], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?))
    })?;
    rows.map(|row| {
        let (element, window_id, reason) = row?;
        Ok(SkippedConstruct {
            element,
            window_id,
            reason: SkipReason::from_label(&reason)
                .ok_or_else(|| IrError::Invariant("driving_file_skip holds a reason this build cannot name"))?,
        })
    })
    .collect()
}

/// Read a view's driving-file registry row, or `None` when no driving
/// file has been loaded.
pub fn get_registry(conn: &Connection, view_id: ViewId) -> Result<Option<DrivingFileRow>, IrError> {
    conn.query_row(
        "SELECT original_path, content_hash, loaded_at, \
                prev_hash, prev_loaded_at, prev_windows, \
                prev_columns, prev_rows, prev_cells \
         FROM driving_file_registry WHERE view_id = ?1",
        params![view_id.0],
        |r| {
            // Every `prev_*` column is written in one statement, so
            // either all are present or none are; keying the whole
            // struct off the hash keeps that as one decision.
            let previous = match r.get::<_, Option<String>>(3)? {
                Some(content_hash) => Some(PreviousDeclaration {
                    content_hash,
                    loaded_at: r.get(4)?,
                    windows: r.get(5)?,
                    columns: r.get(6)?,
                    rows: r.get(7)?,
                    cells: r.get(8)?,
                }),
                None => None,
            };
            Ok(DrivingFileRow {
                original_path: r.get(0)?,
                content_hash: r.get(1)?,
                loaded_at: r.get(2)?,
                previous,
            })
        },
    )
    .map(Some)
    .or_else(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(None),
        other => Err(IrError::from(other)),
    })
}
