//! Prepares the navigation: paints the rows of every table of every published view once, for
//! storage in `nav_prepared_*` ([`crate::ir::nav_prepared`]).
//!
//! The rows are the ones a reading page paints live; the page then applies the current entry, the
//! carried query suffix and the panel's groups to them. A table whose conditions read a query
//! parameter, or, for a table that paints the same rows in every unit, the unit's chunk or file,
//! is left to the live path, as is any table of a view that substitutes a declared realisation
//! (it paints the level the request's toggles hold), as is a table restricted to the current chunk
//! in a view that does not page chunks. A table restricted to the current chunk is prepared per
//! unit.
//!
//! A `node` part paints with the view's entity links, as the presenter addresses a view: the
//! project's root and the carried query suffix are markers the page fills. A reference link
//! depends on the page, so a row set records whether a cell paints an element the view's reference
//! rows match. The cells paint into an HTML id set of their own, so a row set also records the ids
//! it claims.
//!
//! Each table is read by `datei_store` ([`TableReads`]) and painted by `datei_core`
//! ([`paint_table`]): a first painting records the reads it needs, the store answers them, and a
//! second painting replays the answers (ADR-0009).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::Connection;

use crate::config::realisation::{LevelSelector, NONE_LEVEL, TEXT_LEVEL};
use crate::ir::cancel::Cancel;
use crate::ir::db::published_views_in_conn;
use crate::ir::dt_tables::{self, DtTableDef};
use crate::ir::lifecycle::IrDbLifecycle;
use crate::ir::nav_prepared::{self, PreparedTable, ROOT_MARK, SUFFIX_MARK};
use crate::ir::route::list_route_map_ordered;
use crate::ir::types::{NodeId, ViewId};
use crate::ir::view_config::{
    resolve_realisations, resolve_reference_rows, resolve_toggles, resolve_unit_model, resolve_view_realisations,
    UnitModel,
};
use crate::ir::{IrDb, IrError};
use crate::processing::realisation::{analyse, level_without_toggles};
use crate::processing::references::CompiledRow as ReferenceRow;
use crate::processing::substitution::RealisationRender;
use crate::viewer::dt_paint::{depends_on_request, paint_table, ReadCursor, TablePaint};
use crate::viewer::entity_links::{EntityLinkCtx, EntityLinks, LinkSurface};
use crate::viewer::table_reads::TableReads;

/// What a preparation wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepareReport {
    /// The prepared row sets: one per unrestricted table, one per unit of a restricted one.
    pub tables: usize,
    pub rows: usize,
    /// The names of the tables left to the live path.
    pub live: Vec<String>,
}

/// Replace the prepared navigation with one prepared from the current inputs, in one transaction:
/// a failure keeps the previous one.
pub fn prepare(db: &mut IrDb) -> Result<PrepareReport, IrError> {
    prepare_with(db, Cancel::NEVER)
}

/// [`prepare`], asking `cancel` before each table and each unit of a table prepared per unit; a
/// cancel is [`IrError::BuildCancelled`].
pub fn prepare_with(db: &mut IrDb, cancel: Cancel<'_>) -> Result<PrepareReport, IrError> {
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        nav_prepared::clear(conn)?;
        let fingerprint = nav_prepared::inputs(conn)?;
        let mut report = PrepareReport { tables: 0, rows: 0, live: Vec::new() };
        let published = published_views_in_conn(conn)?;
        let entity_links = EntityLinks::presenter(
            &ROOT_MARK.to_string(),
            published.iter().map(|(_, name, _)| name.clone()).collect(),
        );
        for &(view, _, _) in &published {
            let surface = LinkSurface::new(&entity_links, view, &SUFFIX_MARK.to_string());
            let links = match &surface {
                Some(surface) => EntityLinkCtx::build(conn, surface)?,
                None => None,
            };
            let reference_rows = resolve_reference_rows(conn, view)?;
            let paged_chunks = resolve_unit_model(conn, view)? == UnitModel::Chunks;
            let substitutes = view_substitutes(conn, view)?;
            for table in dt_tables::list_tables(conn, view)? {
                cancel.check()?;
                let Some(def) = dt_tables::get_definition(conn, table.id)? else {
                    continue;
                };
                if depends_on_request(&def) || substitutes || (def.restrict_to_current_chunk && !paged_chunks) {
                    report.live.push(table.name.clone());
                    continue;
                }
                let paint = |unit: Option<(usize, NodeId)>| {
                    prepare_table(conn, view, &def, unit, links.as_ref(), &reference_rows)
                };
                if def.restrict_to_current_chunk {
                    for (position, chunk) in list_route_map_ordered(conn, view)?.iter().enumerate() {
                        cancel.check()?;
                        let painted = paint(Some((position, chunk.root_node_id)))?;
                        report.rows += painted.rows.len();
                        report.tables += 1;
                        nav_prepared::store_table(conn, view, table.id, Some(position), &painted)?;
                    }
                } else {
                    let painted = paint(None)?;
                    report.rows += painted.rows.len();
                    report.tables += 1;
                    nav_prepared::store_table(conn, view, table.id, None, &painted)?;
                }
            }
        }
        nav_prepared::write_meta(conn, &fingerprint)?;
        Ok(report)
    })
}

/// Whether the view opts in to substitution on a realisation the project declares and a level
/// other than `text` is reachable for it: the view's level, else the project's, or a level any
/// toggle option binds. Its tables then paint the level the request's toggles hold, so they are
/// left to the live path.
fn view_substitutes(conn: &Connection, view: ViewId) -> Result<bool, IrError> {
    let declared = resolve_realisations(conn)?;
    if declared.is_empty() {
        return Ok(false);
    }
    let settings = resolve_view_realisations(conn, view)?;
    let decl = analyse(&declared);
    let toggles = resolve_toggles(conn, view)?;
    let shows_form = |level: &str| level != TEXT_LEVEL && level != NONE_LEVEL;
    Ok(settings
        .iter()
        .filter(|(_, setting)| setting.substitute)
        .filter_map(|(name, _)| decl.get(name))
        .any(|realisation| {
            let by_default = level_without_toggles(realisation, &settings).is_some_and(|l| shows_form(l.as_str()));
            let by_toggle = toggles
                .iter()
                .flat_map(|toggle| &toggle.options)
                .filter_map(|option| option.levels.get(realisation.name()))
                .any(|selector| matches!(selector, LevelSelector::Named(l) if shows_form(l.as_str())));
            by_default || by_toggle
        }))
}

/// One table's rows for the unit at `position` with root `unit` (`None` for a table that paints
/// the same rows in every unit), in an HTML id set of its own whose ids the rows claim. No request
/// parameters: a table that reads them is left to the live path.
fn prepare_table(
    conn: &Connection,
    view: ViewId,
    def: &DtTableDef,
    unit: Option<(usize, NodeId)>,
    links: Option<&EntityLinkCtx<'_>>,
    reference_rows: &[ReferenceRow],
) -> Result<PreparedTable, IrError> {
    let mut reads = TableReads::read(
        conn,
        view,
        def,
        unit.map(|(_, root)| root),
        unit.map_or(0, |(position, _)| position),
        Arc::new(HashMap::new()),
        &RealisationRender::default(),
    )?;
    let paint = TablePaint {
        def,
        compiled: &reads.compiled,
        env: &reads.env,
        firings: &reads.firings,
        unit_positions: &reads.unit_positions,
        clip: reads.clip,
        reference_rows: Some(reference_rows),
        triggers: &reads.triggers,
    };
    let mut record = ReadCursor::record();
    paint_table(&paint, &mut HashSet::new(), &mut record)?;
    let answers = reads.answer(conn, record.into_reads(), links)?;
    let paint = TablePaint {
        def,
        compiled: &reads.compiled,
        env: &reads.env,
        firings: &reads.firings,
        unit_positions: &reads.unit_positions,
        clip: reads.clip,
        reference_rows: Some(reference_rows),
        triggers: &reads.triggers,
    };
    let mut ids = HashSet::new();
    let mut painted = paint_table(&paint, &mut ids, &mut ReadCursor::replay(answers))?;
    painted.claimed_ids = ids.into_iter().collect();
    painted.claimed_ids.sort();
    Ok(painted)
}
