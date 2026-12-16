//! The writes of `ir/search_index/build`; its reads are `datei_store`'s.

use std::collections::{BTreeSet, HashMap};

pub use datei_store::ir::search_index::build::*;
use rusqlite::{ffi, params, Connection, ErrorCode};
use unicode_normalization::UnicodeNormalization;

use super::{case_term, clear_content, fingerprint, tei_files, views, ENGINE_VERSION};
use crate::ir::cancel::Cancel;
use crate::ir::db::IrDb;
use crate::ir::error::IrError;
use crate::ir::lifecycle::IrDbLifecycle;
use crate::ir::search_profile::SearchProfile;
use crate::ir::search_strings::{
    for_each_search_string_in_file, normalized_case_kept, AncestorSets, ReadingLabel, ReadingRole, SearchString,
    Substitutions, Token, WindowSets,
};
use crate::ir::types::{SourceFileId, ViewId};
use crate::ir::view_config::UnitModel;

/// Build the project's search index, replacing the previous one, in one
/// `BEGIN IMMEDIATE` transaction: a failure keeps the previous index.
///
/// Refused before anything is written: no searched view
/// ([`IrError::InvalidConfig`]); a searched `Chunks` view with bound files
/// but without `route_map` rows, or a searched `DrivenWindows` view with
/// bound files but without windows ([`IrError::InvalidConfig`] naming it);
/// a bound file without a `content_hash`
/// ([`IrError::SearchSourceNotLoaded`]). An error inside one file is
/// [`IrError::SearchIndexBuild`]; a full-text index failing its integrity
/// check is [`IrError::SearchIndexCorrupt`]; another writer holding the
/// project is [`IrError::SearchIndexBusy`].
pub fn build(db: &mut IrDb, progress: impl FnMut(BuildProgress)) -> Result<BuildReport, IrError> {
    build_with(db, progress, Cancel::NEVER)
}

/// [`build`], asking `cancel` before each file, between the rows of a file and of the vocabularies
/// and between the statements that finish the full-text indexes; a cancel is
/// [`IrError::BuildCancelled`].
pub fn build_with(
    db: &mut IrDb,
    mut progress: impl FnMut(BuildProgress),
    cancel: Cancel<'_>,
) -> Result<BuildReport, IrError> {
    // Set once `BEGIN IMMEDIATE` succeeded: only a busy error before it is the lock.
    let mut began = false;
    let result = db.with_lifecycle_tx(|tx| {
        began = true;
        build_in_tx(tx.conn(), &mut progress, cancel)
    });
    match result {
        Err(IrError::Sqlite(rusqlite::Error::SqliteFailure(e, _))) if !began && e.code == ErrorCode::DatabaseBusy => {
            Err(IrError::SearchIndexBusy)
        }
        other => other,
    }
}

fn build_in_tx(
    conn: &Connection,
    progress: &mut impl FnMut(BuildProgress),
    cancel: Cancel<'_>,
) -> Result<BuildReport, IrError> {
    let indexed = select_views(conn)?;
    let fingerprint = fingerprint(conn)?;
    clear_content(conn)?;
    conn.execute_batch(
        "INSERT INTO search_case_fts(search_case_fts, rank) VALUES('automerge', 0);
         INSERT INTO search_norm_case_fts(search_norm_case_fts, rank) VALUES('automerge', 0);",
    )?;

    let profile = IrDb::get_search_profile_in_conn(conn)?;
    let substitutions = Substitutions::new(&profile.substitution);
    let mut sets = AncestorSets::default();
    let mut totals = Totals::default();
    // Row ids ascend in (view id, bind order of files, document order):
    // `search_query::results` names a unit's first row by its lowest id.
    for view in &indexed {
        progress(BuildProgress::ViewStarted { name: view.name.clone() });
        let mut window_sets = WindowSets::default();
        for (done, &file) in view.files.iter().enumerate() {
            cancel.check()?;
            let path: String =
                conn.query_row("SELECT original_path FROM source_files WHERE id = ?1", [file.0], |r| r.get(0))?;
            index_file(
                conn,
                view,
                file,
                &path,
                &profile,
                &substitutions,
                &mut sets,
                &mut window_sets,
                &mut totals,
                cancel,
            )
            .map_err(|source| match source {
                IrError::BuildCancelled => source,
                source => IrError::SearchIndexBuild {
                    view: view.name.clone(),
                    file: path.clone(),
                    source: Box::new(source),
                },
            })?;
            totals.files += 1;
            let done = done + 1;
            if done % PROGRESS_EVERY == 0 || done == view.files.len() {
                progress(BuildProgress::FilesDone { view: view.name.clone(), done, total: view.files.len() });
            }
        }
        let mut insert_window =
            conn.prepare_cached("INSERT INTO search_window_sets (view_id, set_id, window_id) VALUES (?1, ?2, ?3)")?;
        for (set_id, windows) in window_sets.iter() {
            for window_id in windows {
                insert_window.execute(params![view.id.0, set_id, window_id])?;
            }
        }
        if window_sets.outside() > 0 {
            totals.diagnostics.push(Diagnostic::OutsideWindows {
                view_id: view.id,
                view: view.name.clone(),
                nodes: window_sets.outside(),
            });
        }
    }

    let term_count = write_dictionaries(conn, &totals, &sets, cancel)?;
    rebuild_fts(conn, cancel)?;
    conn.execute(
        "INSERT INTO search_index_meta (id, fingerprint, engine_version, built_at, \
         segment_count, row_count, term_count, cap_count) \
         VALUES (1, ?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ','now'), ?3, ?4, ?5, ?6)",
        params![
            fingerprint.overall,
            ENGINE_VERSION,
            totals.segment_count as i64,
            totals.row_count as i64,
            term_count as i64,
            totals.cap_count as i64,
        ],
    )?;
    let mut insert_input = conn.prepare("INSERT INTO search_index_inputs (part, digest) VALUES (?1, ?2)")?;
    for (part, digest) in &fingerprint.parts {
        insert_input.execute(params![part.name(), digest])?;
    }

    Ok(BuildReport {
        views: indexed.len(),
        files: totals.files,
        segment_count: totals.segment_count,
        row_count: totals.row_count,
        term_count,
        diagnostics: totals.diagnostics,
    })
}

/// Walk one bound file of `view` into `search_segments` and `search_rows`,
/// counting into `totals`.
#[allow(clippy::too_many_arguments)]
fn index_file(
    conn: &Connection,
    view: &IndexedView,
    file: SourceFileId,
    path: &str,
    profile: &SearchProfile,
    substitutions: &Substitutions,
    sets: &mut AncestorSets,
    window_sets: &mut WindowSets,
    totals: &mut Totals,
    cancel: Cancel<'_>,
) -> Result<(), IrError> {
    let mut insert_segment = conn.prepare_cached(
        "INSERT INTO search_segments (id, view_id, file_id, segment_seq, reading_index, \
         unit, anchor_node_id, readings, case_forms, dipl, norm, spans, norm_case, norm_spans, \
         src_norm, src_norm_case) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?;
    let mut insert_case = conn.prepare_cached("INSERT INTO search_case_fts (rowid, case_forms) VALUES (?1, ?2)")?;
    let mut insert_norm_case =
        conn.prepare_cached("INSERT INTO search_norm_case_fts (rowid, norm_case, src_norm_case) VALUES (?1, ?2, ?3)")?;
    let mut pending: Vec<PendingRow> = Vec::new();
    for_each_search_string_in_file(conn, view.id, file, profile, sets, window_sets, |s| {
        cancel.check_row(totals.row_count as usize)?;
        totals.row_count += 1;
        let id = totals.row_count as i64;
        if s.reading_index == 0 {
            totals.segment_count += 1;
            if s.capped {
                totals.cap_count += 1;
                totals.diagnostics.push(Diagnostic::Cap {
                    view_id: view.id,
                    view: view.name.clone(),
                    file_id: file,
                    file: path.to_string(),
                    segment_seq: s.segment_seq,
                    combinations: s.combinations,
                });
            }
        }
        let case_forms = join(s.tokens, |t| &t.case_form);
        insert_case.execute(params![id, case_term(&case_forms)])?;
        let norm_case = s
            .norm_tokens
            .iter()
            .map(|t| norm_case_form(t, substitutions))
            .collect::<Vec<_>>();
        let norm_case_text = norm_case.join(" ");
        // The sequences are one unless a place routed a form to one sequence only;
        // only then are the source sequence's normalized forms stored.
        let differ = s.tokens != s.norm_tokens;
        let src_norm_case: Vec<String> = if differ {
            s.tokens.iter().map(|t| norm_case_form(t, substitutions)).collect()
        } else {
            Vec::new()
        };
        let src_norm_case_text = src_norm_case.join(" ");
        insert_norm_case.execute(params![id, case_term(&norm_case_text), case_term(&src_norm_case_text)])?;
        let norm_spans = differ.then(|| spans_blob(s.norm_tokens));
        let src_norm = if differ {
            join(s.tokens, |t| &t.normalized)
        } else {
            String::new()
        };
        insert_segment.execute(params![
            id,
            view.id.0,
            file.0,
            s.segment_seq,
            s.reading_index,
            s.unit,
            s.anchor_node_id.map(|n| n.0),
            readings_text(s.readings),
            case_forms,
            join(s.tokens, |t| &t.diplomatic),
            join(s.norm_tokens, |t| &t.normalized),
            spans_blob(s.tokens),
            norm_case_text,
            norm_spans,
            src_norm,
            src_norm_case_text,
        ])?;
        for t in s.tokens {
            count_token(&mut totals.vocab, t);
        }
        for (t, case_kept) in s.norm_tokens.iter().zip(norm_case) {
            *totals.norm_vocab.entry((case_kept, t.normalized.clone())).or_default() += 1;
        }
        for (t, case_kept) in s.tokens.iter().zip(src_norm_case) {
            *totals.norm_vocab.entry((case_kept, t.normalized.clone())).or_default() += 1;
        }
        pending.push(pending_row(id, s));
        Ok(())
    })?;

    let mut insert_row = conn.prepare_cached(
        "INSERT INTO search_rows (id, view_id, file_id, segment_seq, unit, last_unit, \
         ancestor_mask, doc_first, doc_last) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    for (n, row) in pending.into_iter().enumerate() {
        cancel.check_row(n)?;
        insert_row.execute(params![
            row.id,
            view.id.0,
            file.0,
            row.segment_seq,
            row.unit,
            row.last_unit,
            ancestor_mask(&row.set_ids, sets),
            row.doc_first,
            row.doc_last,
        ])?;
    }
    Ok(())
}

/// Write `search_vocab` and `search_norm_vocab`, the ancestor atoms and
/// sets, the FST of the distinct normalized terms (of both sequences) and the diagnostics; returns
/// the term count.
fn write_dictionaries(
    conn: &Connection,
    totals: &Totals,
    sets: &AncestorSets,
    cancel: Cancel<'_>,
) -> Result<u64, IrError> {
    let mut insert_vocab =
        conn.prepare("INSERT INTO search_vocab (case_form, dipl, norm, freq) VALUES (?1, ?2, ?3, ?4)")?;
    for (n, (case_form, e)) in totals.vocab.iter().enumerate() {
        cancel.check_row(n)?;
        insert_vocab.execute(params![case_form, e.dipl, e.norm, e.freq])?;
    }

    let mut insert_norm_vocab =
        conn.prepare("INSERT INTO search_norm_vocab (norm_case, norm, freq) VALUES (?1, ?2, ?3)")?;
    for (n, ((norm_case, norm), freq)) in totals.norm_vocab.iter().enumerate() {
        cancel.check_row(n)?;
        insert_norm_vocab.execute(params![norm_case, norm, freq])?;
    }

    let mut insert_atom = conn.prepare("INSERT INTO search_ancestor_atoms (id, atom) VALUES (?1, ?2)")?;
    for (id, atom) in sets.atoms().iter().enumerate() {
        insert_atom.execute(params![id as i64, atom])?;
    }
    let mut insert_set = conn.prepare("INSERT INTO search_ancestor_sets (set_id, atom_id) VALUES (?1, ?2)")?;
    for (set_id, atoms) in sets.sets().iter().enumerate() {
        for atom_id in atoms {
            insert_set.execute(params![set_id as i64, atom_id])?;
        }
    }

    let terms: BTreeSet<&str> = totals.norm_vocab.keys().map(|(_, n)| n.as_str()).collect();
    let fst =
        fst::Set::from_iter(&terms).map_err(|_| IrError::Invariant("search terms are not sorted and distinct"))?;
    conn.execute("INSERT INTO search_fst (id, bytes) VALUES (1, ?1)", [fst.as_fst().as_bytes()])?;

    let mut insert_diagnostic = conn.prepare(
        "INSERT INTO search_diagnostics (kind, view_id, file_id, segment_seq, message) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for d in &totals.diagnostics {
        let (view_id, file_id, segment_seq) = match d {
            Diagnostic::Cap { view_id, file_id, segment_seq, .. } => (view_id, Some(file_id.0), Some(segment_seq)),
            Diagnostic::OutsideWindows { view_id, .. } => (view_id, None, None),
        };
        insert_diagnostic.execute(params![d.kind(), view_id.0, file_id, segment_seq, d.message()])?;
    }
    Ok(terms.len() as u64)
}

/// Rebuild `search_fts` from `search_segments` with automerge off, optimize
/// it, `search_case_fts` and `search_norm_case_fts`, set automerge back to
/// SQLite's default and check the integrity of all three.
fn rebuild_fts(conn: &Connection, cancel: Cancel<'_>) -> Result<(), IrError> {
    for statement in [
        "INSERT INTO search_fts(search_fts, rank) VALUES('automerge', 0)",
        "INSERT INTO search_fts(search_fts) VALUES('rebuild')",
        "INSERT INTO search_fts(search_fts) VALUES('optimize')",
        "INSERT INTO search_fts(search_fts, rank) VALUES('automerge', 4)",
        "INSERT INTO search_case_fts(search_case_fts) VALUES('optimize')",
        "INSERT INTO search_case_fts(search_case_fts, rank) VALUES('automerge', 4)",
        "INSERT INTO search_norm_case_fts(search_norm_case_fts) VALUES('optimize')",
        "INSERT INTO search_norm_case_fts(search_norm_case_fts, rank) VALUES('automerge', 4)",
    ] {
        cancel.check()?;
        conn.execute_batch(statement)?;
    }
    for statement in [
        "INSERT INTO search_fts(search_fts, rank) VALUES('integrity-check', 1)",
        "INSERT INTO search_case_fts(search_case_fts, rank) VALUES('integrity-check', 1)",
        "INSERT INTO search_norm_case_fts(search_norm_case_fts, rank) VALUES('integrity-check', 1)",
    ] {
        cancel.check()?;
        conn.execute_batch(statement).map_err(integrity_error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_corrupt_vtab_from_the_integrity_check_is_search_index_corrupt() {
        let corrupt = rusqlite::Error::SqliteFailure(
            ffi::Error::new(ffi::SQLITE_CORRUPT_VTAB),
            Some("fts5: checksum mismatch".into()),
        );
        let err = integrity_error(corrupt);
        assert!(matches!(err, IrError::SearchIndexCorrupt { .. }), "{err:?}");
        assert!(
            err.to_string().contains("the full-text index failed its integrity check"),
            "{err}"
        );
    }
}

/// A searched view with bound TEI files.
pub struct IndexedView {
    id: ViewId,
    name: String,
    files: Vec<SourceFileId>,
}

/// The diplomatic and normalized forms of a case form, and its token count.
struct VocabEntry {
    dipl: String,
    norm: String,
    freq: i64,
}

/// What the walk accumulates across files, apart from the ancestor sets.
#[derive(Default)]
pub struct Totals {
    /// Keyed by case form: under one profile a token's other forms are
    /// functions of its case form.
    vocab: HashMap<String, VocabEntry>,
    /// The normalized sequence's tokens and, where the sequences differ,
    /// the source sequence's normalized forms, keyed by case-kept and folded
    /// normalized form, with their counts.
    norm_vocab: HashMap<(String, String), i64>,
    segment_count: u64,
    row_count: u64,
    cap_count: u64,
    files: usize,
    diagnostics: Vec<Diagnostic>,
}

/// A `search_rows` row, its mask computed once the file is walked.
pub struct PendingRow {
    id: i64,
    segment_seq: u32,
    unit: i64,
    last_unit: i64,
    doc_first: i64,
    doc_last: i64,
    set_ids: Vec<u32>,
}

/// The views to index, by id. A searched view without bound TEI files has
/// nothing to index and is left out.
pub fn select_views(conn: &Connection) -> Result<Vec<IndexedView>, IrError> {
    if !super::has_searched_view(conn)? {
        return Err(IrError::InvalidConfig(
            "no view is searched: every view sets search.exclude".into(),
        ));
    }
    let mut indexed = Vec::new();
    for view in views(conn)? {
        let Some(units) = view.searched else {
            continue;
        };
        let files = tei_files(conn, view.id)?;
        if files.is_empty() {
            continue;
        }
        let units_source = match units {
            UnitModel::Chunks => Some((
                "SELECT count(*) FROM route_map WHERE view_id = ?1",
                "has no chunks; rebuild its route map before building the search index",
            )),
            UnitModel::DrivenWindows => Some((
                "SELECT count(*) FROM driven_window WHERE view_id = ?1",
                "has no windows; load its driving file before building the search index",
            )),
            UnitModel::Whole => None,
        };
        if let Some((count_sql, problem)) = units_source {
            let count: i64 = conn.query_row(count_sql, [view.id.0], |r| r.get(0))?;
            if count == 0 {
                return Err(IrError::InvalidConfig(format!("view '{}' {problem}", view.name)));
            }
        }
        indexed.push(IndexedView { id: view.id, name: view.name, files });
    }
    Ok(indexed)
}

/// A normalized-sequence token's case-kept form: its source characters with
/// marks removed and the substitutions applied, case kept. Never empty, like
/// the folded forms.
pub fn norm_case_form(t: &Token, subs: &Substitutions) -> String {
    let source: String = t.case_form.nfc().collect();
    let case_kept = normalized_case_kept(&source, subs);
    if case_kept.is_empty() {
        source
    } else {
        case_kept
    }
}

fn count_token(vocab: &mut HashMap<String, VocabEntry>, t: &Token) {
    debug_assert!(
        [&t.case_form, &t.diplomatic, &t.normalized]
            .iter()
            .all(|f| !f.is_empty() && !f.contains(char::is_whitespace)),
        "a token's forms are non-empty and free of whitespace: {t:?}"
    );
    match vocab.get_mut(t.case_form.as_str()) {
        Some(entry) => entry.freq += 1,
        None => {
            vocab.insert(
                t.case_form.clone(),
                VocabEntry {
                    dipl: t.diplomatic.clone(),
                    norm: t.normalized.clone(),
                    freq: 1,
                },
            );
        }
    }
}

pub fn integrity_error(e: rusqlite::Error) -> IrError {
    match e {
        rusqlite::Error::SqliteFailure(f, _) if f.extended_code == ffi::SQLITE_CORRUPT_VTAB => {
            IrError::SearchIndexCorrupt { source: e }
        }
        e => e.into(),
    }
}

pub fn join(tokens: &[Token], form: impl Fn(&Token) -> &str) -> String {
    tokens.iter().map(form).collect::<Vec<_>>().join(" ")
}

/// One label per line: element, role and `@wit` (empty when absent),
/// separated by tabs.
pub fn readings_text(readings: &[ReadingLabel]) -> String {
    readings
        .iter()
        .map(|l| {
            let role = match l.role {
                ReadingRole::Reading => "reading",
                ReadingRole::Present => "present",
                ReadingRole::Absent => "absent",
            };
            format!("{}\t{role}\t{}", l.element, l.wit.as_deref().unwrap_or(""))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Little-endian: u32 token count; per token u32 span count; per span i64
/// text_node_id, i64 doc_order, u32 char_start, u32 char_end, u32
/// ancestor_set_id.
pub fn spans_blob(tokens: &[Token]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((tokens.len() as u32).to_le_bytes());
    for t in tokens {
        out.extend((t.spans.len() as u32).to_le_bytes());
        for sp in &t.spans {
            out.extend(sp.text_node_id.0.to_le_bytes());
            out.extend(sp.doc_order.to_le_bytes());
            out.extend(sp.char_start.to_le_bytes());
            out.extend(sp.char_end.to_le_bytes());
            out.extend(sp.ancestor_set_id.to_le_bytes());
        }
    }
    out
}

pub fn pending_row(id: i64, s: &SearchString<'_>) -> PendingRow {
    let mut set_ids: Vec<u32> = s
        .tokens
        .iter()
        .chain(s.norm_tokens)
        .flat_map(|t| &t.spans)
        .map(|sp| sp.ancestor_set_id)
        .collect();
    set_ids.sort_unstable();
    set_ids.dedup();
    PendingRow {
        id,
        segment_seq: s.segment_seq,
        unit: s.unit,
        last_unit: s.last_unit,
        doc_first: s.doc_first,
        doc_last: s.doc_last,
        set_ids,
    }
}

/// Bit n for each atom id n below 63 of the sets; bit 63 for any higher.
pub fn ancestor_mask(set_ids: &[u32], sets: &AncestorSets) -> i64 {
    let mut mask = 0u64;
    for &set_id in set_ids {
        for &atom_id in &sets.sets()[set_id as usize] {
            mask |= 1u64 << atom_id.min(63);
        }
    }
    // Stored as i64: bit 63 is the sign bit.
    mask as i64
}
