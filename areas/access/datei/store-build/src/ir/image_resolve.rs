//! The resolve pass of the image maps: binds each loaded map's images to
//! the anchor elements its rules select, with the range of its file each
//! anchor governs (`image`, `image_anchor`). Derived state, a function of
//! `nodes` and the map's rows alone, written only here; nothing goes onto
//! `nodes` or `attributes`, and no host is asked anything.
//!
//! A map is resolved over every file when it is loaded and when derived
//! state is rebuilt, and over one file when that file is loaded. Every
//! write here clears the built indexes, which read these rows.
//! `docs/src/datei/images.md` describes the rules.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use super::db::clear_built_indexes;
use super::error::IrError;
use super::image_map::{self, IiifVersion, ImageMap, KeyPart, Rule, Scope, Source};
use super::image_table::TableRow;
use super::types::SourceFileId;
use crate::processing::selector_match::{self, NodeFacts, ParsedSelector};

/// How many entries of each report category are listed; the count covers
/// every entry.
pub const LISTED: usize = 20;

/// What a project-wide resolve of one map found that an operator may want
/// to fix. It never fails a load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageMapReport {
    /// Rules whose selector matched no element of any file.
    pub rules_without_match: Listing<String>,
    /// Anchors whose key has no row in their source's table; `value` is
    /// the key.
    pub keys_without_row: Listing<AnchorEntry>,
    /// Table rows that no anchor bound.
    pub unused_rows: Listing<RowEntry>,
    /// Anchors whose key is empty: a part read no value.
    pub empty_keys: Listing<AnchorEntry>,
    /// Anchors whose value a part's regex did not match; `value` is that
    /// value.
    pub regex_misses: Listing<AnchorEntry>,
    /// Anchors whose key is only dots, which no URL can carry; `value` is
    /// the key.
    pub dot_keys: Listing<AnchorEntry>,
}

/// The first [`LISTED`] entries of a category, in resolve order (file,
/// anchor, rule), and how many there are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing<T> {
    pub first: Vec<T>,
    pub count: usize,
}

impl<T> Default for Listing<T> {
    fn default() -> Self {
        Listing { first: Vec::new(), count: 0 }
    }
}

impl<T> Listing<T> {
    fn push(&mut self, entry: T) {
        if self.first.len() < LISTED {
            self.first.push(entry);
        }
        self.count += 1;
    }
}

/// An anchor a report names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorEntry {
    /// The file's logical path.
    pub file: String,
    pub durable_id: Option<String>,
    pub rule: String,
    /// What the category says it is.
    pub value: String,
}

/// A table row a report names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowEntry {
    /// The table's logical path.
    pub table: String,
    pub line: usize,
    pub key: String,
    pub value: String,
}

/// Resolves every loaded map over every file, in map-name order. Starts
/// from no images, so the same inputs give the same image ids.
pub fn resolve_all(conn: &Connection) -> Result<Vec<(String, ImageMapReport)>, IrError> {
    remove_all(conn)?;
    let mut out = Vec::new();
    for map in image_map::list(conn)? {
        out.push((map.name, resolve_map(conn, map.id)?));
    }
    Ok(out)
}

/// Resolves the map `map_id` over every file, replacing its images.
pub fn resolve_map(conn: &Connection, map_id: i64) -> Result<ImageMapReport, IrError> {
    let mut report = ImageMapReport::default();
    run(conn, map_id, Over::Project(&mut report))?;
    Ok(report)
}

/// Resolves every loaded map over the file `sf`, whose nodes were just
/// replaced, then removes those of `bound_before` that no anchor binds any
/// more: the images its anchors bound before, which the caller reads with
/// [`images_of_file`] before the nodes go (they take the anchors with them).
pub fn resolve_file(conn: &Connection, sf: SourceFileId, bound_before: &[i64]) -> Result<(), IrError> {
    for map in image_map::list(conn)? {
        run(conn, map.id, Over::File(sf))?;
    }
    remove_unbound(conn, bound_before)
}

/// The images the anchors of file `sf` bind.
pub fn images_of_file(conn: &Connection, sf: SourceFileId) -> Result<Vec<i64>, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT image_id FROM image_anchor INDEXED BY idx_image_anchor_range \
         WHERE source_file_id = ?1",
    )?;
    let rows = stmt.query_map(params![sf.0], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Removes every image, and with them every anchor.
pub fn remove_all(conn: &Connection) -> Result<(), IrError> {
    if conn.execute("DELETE FROM image", [])? > 0 {
        clear_built_indexes(conn)?;
    }
    Ok(())
}

/// Removes those of `images` that no anchor binds.
pub fn remove_unbound(conn: &Connection, images: &[i64]) -> Result<(), IrError> {
    let mut stmt = conn.prepare_cached(
        "DELETE FROM image WHERE id = ?1 \
         AND NOT EXISTS (SELECT 1 FROM image_anchor a WHERE a.image_id = ?1)",
    )?;
    let mut removed = 0;
    for id in images {
        removed += stmt.execute(params![id])?;
    }
    if removed > 0 {
        clear_built_indexes(conn)?;
    }
    Ok(())
}

/// What a [`run`] resolves over.
enum Over<'r> {
    /// Every file: the map's images are replaced, and the report filled.
    Project(&'r mut ImageMapReport),
    /// One file: its anchors of the map are replaced; images it no longer
    /// binds are the caller's to remove.
    File(SourceFileId),
}

/// A TEI file to resolve over: its id and logical path.
struct File {
    id: SourceFileId,
    path: String,
}

/// Every TEI file, or the file `only`, by id.
fn tei_files(conn: &Connection, only: Option<SourceFileId>) -> Result<Vec<File>, IrError> {
    let mut stmt = conn.prepare(
        "SELECT id, original_path FROM source_files \
         WHERE category = 'tei' AND (?1 IS NULL OR id = ?1) ORDER BY id",
    )?;
    let rows = stmt.query_map(params![only.map(|f| f.0)], |r| {
        Ok(File { id: SourceFileId(r.get(0)?), path: r.get(1)? })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// One image an anchor binds, before it is written.
struct Binding {
    sf: i64,
    doc_order: i64,
    rule: usize,
    /// The image's place among the anchor's images of `rule`.
    n: usize,
    /// The table row, `None` for a source without a table.
    row: Option<TableRow>,
    node_id: i64,
    stream_root: Option<i64>,
    governs_to: i64,
    key: String,
}

/// Resolves `map_id` over what `over` names and writes the result.
fn run(conn: &Connection, map_id: i64, mut over: Over<'_>) -> Result<(), IrError> {
    let map = image_map::read(conn, map_id)?;
    let rules = compile(&map)?;
    let files = tei_files(
        conn,
        match over {
            Over::Project(_) => None,
            Over::File(sf) => Some(sf),
        },
    )?;

    let mut matched = vec![false; rules.len()];
    // Bound table rows, as (table, line): two sources may share a table.
    let mut used: HashSet<(&str, usize)> = HashSet::new();
    let mut bindings = Vec::new();
    for file in &files {
        for outcome in resolve_in_file(conn, map_id, file, &map, &rules)? {
            matched[outcome.rule] = true;
            let entry = |value: String| AnchorEntry {
                file: file.path.clone(),
                durable_id: outcome.anchor.durable_id.clone(),
                rule: map.rules[outcome.rule].name.clone(),
                value,
            };
            let report = match &mut over {
                Over::Project(report) => Some(&mut **report),
                Over::File(_) => None,
            };
            match (outcome.result, report) {
                (KeyResult::Empty, Some(r)) => r.empty_keys.push(entry(String::new())),
                (KeyResult::RegexMiss(value), Some(r)) => r.regex_misses.push(entry(value)),
                (KeyResult::NoRow(key), Some(r)) => r.keys_without_row.push(entry(key)),
                (KeyResult::OnlyDots(key), Some(r)) => r.dot_keys.push(entry(key)),
                (
                    KeyResult::Empty
                    | KeyResult::RegexMiss(_)
                    | KeyResult::NoRow(_)
                    | KeyResult::OnlyDots(_)
                    | KeyResult::Suppressed,
                    _,
                ) => {}
                (KeyResult::Images { key, rows }, _) => {
                    let table = &map.sources[rules[outcome.rule].source].table;
                    for (n, row) in rows.into_iter().enumerate() {
                        if let (Some(table), Some(row)) = (table, &row) {
                            used.insert((table.as_str(), row.line));
                        }
                        bindings.push(Binding {
                            sf: file.id.0,
                            doc_order: outcome.anchor.doc_order,
                            rule: outcome.rule,
                            n,
                            row,
                            node_id: outcome.anchor.id,
                            stream_root: outcome.anchor.stream_root,
                            governs_to: outcome.governs_to,
                            key: key.clone(),
                        });
                    }
                }
            }
        }
    }

    match over {
        Over::Project(report) => {
            for (rule, matched) in map.rules.iter().zip(&matched) {
                if !matched {
                    report.rules_without_match.push(rule.name.clone());
                }
            }
            let tables = image_map::table_rows(conn, map_id)?;
            let mut listed: HashSet<(&str, usize)> = HashSet::new();
            for source in &map.sources {
                let Some(table) = &source.table else {
                    continue;
                };
                for row in tables.get(&source.name).map(Vec::as_slice).unwrap_or_default() {
                    let at = (table.as_str(), row.line);
                    if !used.contains(&at) && listed.insert(at) {
                        report.unused_rows.push(RowEntry {
                            table: table.as_str().to_string(),
                            line: row.line,
                            key: row.key.clone(),
                            value: row.value.clone(),
                        });
                    }
                }
            }
            conn.execute("DELETE FROM image WHERE map_id = ?1", params![map_id])?;
        }
        Over::File(sf) => {
            conn.execute(
                "DELETE FROM image_anchor WHERE source_file_id = ?1 \
                 AND image_id IN (SELECT id FROM image WHERE map_id = ?2)",
                params![sf.0, map_id],
            )?;
        }
    }

    bindings.sort_by_key(|b| (b.sf, b.doc_order, b.rule, b.n));
    write(conn, map_id, &map, &rules, &bindings)?;
    for file in &files {
        number_anchors(conn, file.id)?;
    }
    clear_built_indexes(conn)
}

/// Numbers the anchors of file `sf` per role (`image_anchor.number`), in
/// the order `ir::image_query` reads them, over every map: the number an
/// unlabelled image is named by, the same in a link and in a viewer.
pub(crate) fn number_anchors(conn: &Connection, sf: SourceFileId) -> Result<(), IrError> {
    conn.prepare_cached(
        "UPDATE image_anchor SET number = numbered.number \
         FROM (SELECT a.node_id, a.image_id, a.role, ROW_NUMBER() OVER ( \
                   PARTITION BY a.role ORDER BY a.governs_from, m.name, a.ordinal, a.node_id, a.image_id \
               ) AS number \
               FROM image_anchor a JOIN image i ON i.id = a.image_id JOIN image_map m ON m.id = i.map_id \
               WHERE a.source_file_id = ?1) AS numbered \
         WHERE image_anchor.node_id = numbered.node_id AND image_anchor.image_id = numbered.image_id \
           AND image_anchor.role = numbered.role",
    )?
    .execute(params![sf.0])?;
    Ok(())
}

/// How many [`route_key`] attempts an image gets; 64-bit keys make a second
/// one unlikely, so running out means the attempts do not vary.
const MAX_ROUTE_KEY_ATTEMPTS: u32 = 16;

/// The route key of an image, the address a reading route names it by: 16
/// hex digits of the SHA-256 of its map's name, its source's name, its key
/// and its value, each length-prefixed, then `attempt` when it is above 0.
/// It depends on nothing a rebuild changes, so it lasts while the map and
/// the edition keep the image. [`write`] takes the first attempt no other
/// image holds, so after a collision the key depends on which image
/// claimed it first: the stored `image.route_key` is the address, never a
/// key derived again.
pub fn route_key(map: &str, source: &str, key: &str, value: &str, attempt: u32) -> String {
    let mut hash = Sha256::new();
    for part in [map, source, key, value] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    if attempt > 0 {
        hash.update(attempt.to_be_bytes());
    }
    let digest = hash.finalize();
    let mut first = [0; 8];
    first.copy_from_slice(&digest[..8]);
    format!("{:016x}", u64::from_be_bytes(first))
}

/// Writes `bindings` (sorted) as anchors of the map, and the images they
/// bind that it lacks, each with the next free id and its [`route_key`].
/// Ids are stable only until the map or a file is resolved again; they are
/// no address.
fn write(
    conn: &Connection,
    map_id: i64,
    map: &ImageMap,
    rules: &[Compiled<'_>],
    bindings: &[Binding],
) -> Result<(), IrError> {
    let mut next: i64 = conn.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM image", [], |r| r.get(0))?;
    let map_name: String = conn.query_row("SELECT name FROM image_map WHERE id = ?1", params![map_id], |r| r.get(0))?;
    let mut route_key_holders = conn.prepare_cached("SELECT COUNT(*) FROM image WHERE route_key = ?1")?;
    let mut find_image =
        conn.prepare_cached("SELECT id FROM image WHERE map_id = ?1 AND source = ?2 AND key = ?3 AND value = ?4")?;
    let mut insert_image = conn.prepare_cached(
        "INSERT INTO image (id, map_id, source, key, value, service_url, full_url, permalink, label, route_key) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    let mut insert_anchor = conn.prepare_cached(
        "INSERT OR IGNORE INTO image_anchor \
         (node_id, image_id, role, source_file_id, stream_root, ordinal, governs_from, governs_to, label) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    let mut previous_node = None;
    let mut ordinal = 0;
    for b in bindings {
        let rule = &map.rules[b.rule];
        let source = &map.sources[rules[b.rule].source];
        let value = b.row.as_ref().map(|r| r.value.as_str());
        let stored_value = value.unwrap_or("");
        let found: Option<i64> = find_image
            .query_row(params![map_id, source.name, b.key, stored_value], |r| r.get(0))
            .optional()?;
        let id = match found {
            Some(id) => id,
            None => {
                let (service, full, permalink) = addresses(source, &b.key, value);
                let mut free = None;
                for attempt in 0..MAX_ROUTE_KEY_ATTEMPTS {
                    let candidate = route_key(&map_name, &source.name, &b.key, stored_value, attempt);
                    if route_key_holders.query_row(params![candidate], |r| r.get::<_, i64>(0))? == 0 {
                        free = Some(candidate);
                        break;
                    }
                }
                let route_key = free.ok_or(IrError::Invariant("an image's route key attempts are all taken"))?;
                insert_image.execute(params![
                    next,
                    map_id,
                    source.name,
                    b.key,
                    stored_value,
                    service,
                    full,
                    permalink,
                    b.row.as_ref().and_then(|r| r.label.as_deref()),
                    route_key,
                ])?;
                next += 1;
                next - 1
            }
        };
        ordinal = if previous_node == Some(b.node_id) {
            ordinal + 1
        } else {
            0
        };
        previous_node = Some(b.node_id);
        insert_anchor.execute(params![
            b.node_id,
            id,
            rule.role,
            b.sf,
            b.stream_root,
            ordinal,
            b.doc_order,
            b.governs_to,
            rule.label,
        ])?;
    }
    Ok(())
}

/// The service URL, the full-image URL and the permalink of the image of
/// `key` (and the table `value`) of `source`.
fn addresses(source: &Source, key: &str, value: Option<&str>) -> (String, String, Option<String>) {
    let service = source.template.fill(key, value).trim_end_matches('/').to_string();
    let size = match source.iiif_version {
        IiifVersion::V2 => "full",
        IiifVersion::V3 => "max",
    };
    let full = format!("{service}/full/{size}/0/default.jpg");
    let permalink = source.permalink.as_ref().map(|p| p.fill(key, value));
    (service, full, permalink)
}

// ===== Rules ============================================================

/// A rule ready to match: its selector parsed, its regexes compiled, its
/// source and fallback chain as indexes.
struct Compiled<'m> {
    selector: ParsedSelector,
    source: usize,
    parts: Vec<Part<'m>>,
    /// The rules this one stands in for, transitively.
    chain: Vec<usize>,
}

enum Part<'m> {
    Attribute {
        name: &'m str,
        regex: Option<regex::Regex>,
    },
    XmlId {
        regex: Option<regex::Regex>,
    },
    Ancestor {
        /// As the map gives it: the key of [`FileReader::ancestor_values`]'s cache.
        text: &'m str,
        selector: ParsedSelector,
        attribute: &'m str,
        regex: Option<regex::Regex>,
    },
    Text(&'m str),
}

fn compile(map: &ImageMap) -> Result<Vec<Compiled<'_>>, IrError> {
    let stored = || IrError::Invariant("a stored image map rule is valid");
    let regex = |r: &Option<String>| r.as_deref().map(image_map::key_regex).transpose().map_err(|_| stored());
    let parse = |s: &str| selector_match::parse(s).map_err(|_| stored());
    let by_name: HashMap<&str, usize> = map.rules.iter().enumerate().map(|(i, r)| (r.name.as_str(), i)).collect();
    let mut out = Vec::new();
    for rule in &map.rules {
        let parts = rule
            .key
            .iter()
            .map(|part| {
                Ok(match part {
                    KeyPart::Attribute { name, regex: r } => Part::Attribute { name, regex: regex(r)? },
                    KeyPart::XmlId { regex: r } => Part::XmlId { regex: regex(r)? },
                    KeyPart::Ancestor { selector, attribute, regex: r } => Part::Ancestor {
                        text: selector,
                        selector: parse(selector)?,
                        attribute,
                        regex: regex(r)?,
                    },
                    KeyPart::Text(text) => Part::Text(text),
                })
            })
            .collect::<Result<_, IrError>>()?;
        let mut chain = Vec::new();
        let mut next = rule.fallback.as_deref();
        while let Some(name) = next {
            let idx = *by_name.get(name).ok_or_else(stored)?;
            if chain.contains(&idx) {
                return Err(IrError::Invariant("a stored image map has no fallback cycle"));
            }
            chain.push(idx);
            next = map.rules[idx].fallback.as_deref();
        }
        out.push(Compiled {
            selector: parse(&rule.selector)?,
            source: map
                .sources
                .iter()
                .position(|s| s.name == rule.source)
                .ok_or(IrError::Invariant("a stored image map rule names a source of its map"))?,
            parts,
            chain,
        });
    }
    Ok(out)
}

// ===== One file =========================================================

/// An element of a file, as the pass reads it.
#[derive(Clone)]
struct Element {
    id: i64,
    doc_order: i64,
    subtree_end: i64,
    /// The `xml:id` as the TEI gives it.
    xml_id: Option<String>,
    durable_id: Option<String>,
    /// The innermost stream container enclosing it, `None` for the main
    /// stream.
    stream_root: Option<i64>,
}

/// What one rule made of one anchor.
struct Outcome {
    rule: usize,
    anchor: Element,
    governs_to: i64,
    result: KeyResult,
}

enum KeyResult {
    /// Each image: its table row, `None` for a source without a table.
    Images {
        key: String,
        rows: Vec<Option<TableRow>>,
    },
    Empty,
    RegexMiss(String),
    NoRow(String),
    OnlyDots(String),
    /// A rule this one stands in for bound an image to the anchor.
    Suppressed,
}

/// Every anchor of `file` with what each rule of the map `map_id` made of
/// it, in rule order.
fn resolve_in_file(
    conn: &Connection,
    map_id: i64,
    file: &File,
    map: &ImageMap,
    rules: &[Compiled<'_>],
) -> Result<Vec<Outcome>, IrError> {
    let mut reader = FileReader::new(conn, file.id)?;
    let Some(root_end) = reader.root_end()? else {
        return Ok(Vec::new());
    };
    let mut outcomes: Vec<Outcome> = Vec::new();
    for (idx, (rule, compiled)) in map.rules.iter().zip(rules).enumerate() {
        let streams = reader.containers(&rule.streams)?;
        let mut elements = reader.elements(compiled.selector.element())?;
        let positions: Vec<i64> = elements.iter().map(|e| e.doc_order).collect();
        for (element, container) in elements.iter_mut().zip(innermost(&streams, &positions)) {
            element.stream_root = container.map(|(_, _, id)| id);
        }
        let ancestors = compiled
            .parts
            .iter()
            .map(|part| match part {
                Part::Ancestor { text, selector, attribute, .. } => {
                    reader.ancestor_values(text, selector, attribute, &positions).map(Some)
                }
                _ => Ok(None),
            })
            .collect::<Result<Vec<_>, IrError>>()?;
        let ends = governed_ends(rule, &elements, &streams, root_end);
        for (at, (element, governs_to)) in elements.into_iter().zip(ends).enumerate() {
            let facts = NodeFacts::new(compiled.selector.element(), reader.attributes(element.id)?, HashSet::new());
            if !selector_match::matches(&compiled.selector, &facts) {
                continue;
            }
            let result = match key(compiled, &element, &facts.attributes, &ancestors, at) {
                Err(result) => result,
                Ok(key) => match &map.sources[compiled.source].table {
                    None => KeyResult::Images { key, rows: vec![None] },
                    Some(_) => {
                        let rows = table_rows_of(conn, map_id, compiled.source, &key)?;
                        if rows.is_empty() {
                            KeyResult::NoRow(key)
                        } else {
                            KeyResult::Images { key, rows: rows.into_iter().map(Some).collect() }
                        }
                    }
                },
            };
            outcomes.push(Outcome { rule: idx, anchor: element, governs_to, result });
        }
    }

    // A rule binds where every rule it stands in for bound nothing.
    let bound: HashSet<(usize, i64)> = outcomes
        .iter()
        .filter(|o| matches!(&o.result, KeyResult::Images { rows, .. } if !rows.is_empty()))
        .map(|o| (o.rule, o.anchor.id))
        .collect();
    for outcome in &mut outcomes {
        if rules[outcome.rule]
            .chain
            .iter()
            .any(|&c| bound.contains(&(c, outcome.anchor.id)))
        {
            outcome.result = KeyResult::Suppressed;
        }
    }
    outcomes.sort_by_key(|o| (o.anchor.doc_order, o.rule));
    Ok(outcomes)
}

/// Where each of `elements` (one rule's, in document order) stops
/// governing. An element-scoped anchor governs its subtree. A
/// milestone-scoped one governs up to just before the next element of its
/// name in its stream, else to the end of its stream: its container's, or
/// for the main stream the file's.
fn governed_ends(rule: &Rule, elements: &[Element], streams: &[(i64, i64, i64)], root_end: i64) -> Vec<i64> {
    if rule.scope == Scope::Element {
        return elements.iter().map(|e| e.subtree_end).collect();
    }
    let stream_end: HashMap<i64, i64> = streams.iter().map(|&(_, end, id)| (id, end)).collect();
    let mut ends: Vec<i64> = elements
        .iter()
        .map(|e| e.stream_root.map_or(root_end, |s| stream_end[&s]))
        .collect();
    let mut last: HashMap<Option<i64>, usize> = HashMap::new();
    for (idx, element) in elements.iter().enumerate() {
        if let Some(prev) = last.insert(element.stream_root, idx) {
            ends[prev] = element.doc_order - 1;
        }
    }
    ends
}

/// For each of `positions` (ascending), the innermost of `intervals`
/// (`(start, end, id)`, nested or disjoint, ascending by start) that
/// starts before it and ends at or after it.
fn innermost(intervals: &[(i64, i64, i64)], positions: &[i64]) -> Vec<Option<(i64, i64, i64)>> {
    let mut out = Vec::with_capacity(positions.len());
    let mut open: Vec<(i64, i64, i64)> = Vec::new();
    let mut next = 0;
    for &p in positions {
        while next < intervals.len() && intervals[next].0 < p {
            let interval = intervals[next];
            while open.last().is_some_and(|top| top.1 < interval.0) {
                open.pop();
            }
            open.push(interval);
            next += 1;
        }
        while open.last().is_some_and(|top| top.1 < p) {
            open.pop();
        }
        out.push(open.last().copied());
    }
    out
}

/// The rows of source `source_idx`'s table of the map `map_id` for `key`,
/// in row order.
fn table_rows_of(conn: &Connection, map_id: i64, source_idx: usize, key: &str) -> Result<Vec<TableRow>, IrError> {
    let mut stmt = conn.prepare_cached(
        "SELECT line, value, label FROM image_map_table_row \
         WHERE map_id = ?1 AND source_idx = ?2 AND key = ?3 ORDER BY row_idx",
    )?;
    let rows = stmt.query_map(params![map_id, source_idx as i64, key], |r| {
        Ok(TableRow {
            line: r.get::<_, i64>(0)? as usize,
            key: key.to_string(),
            value: r.get(1)?,
            label: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The key `rule` forms for `anchor`, the `at`-th element of its name, or
/// why it forms none. `ancestors` holds, per part, an ancestor part's value
/// for each element of the name.
fn key(
    rule: &Compiled<'_>,
    anchor: &Element,
    attributes: &HashMap<String, String>,
    ancestors: &[Option<Vec<Option<String>>>],
    at: usize,
) -> Result<String, KeyResult> {
    let mut key = String::new();
    for (part, ancestor) in rule.parts.iter().zip(ancestors) {
        let (value, regex) = match part {
            Part::Text(text) => {
                key.push_str(text);
                continue;
            }
            Part::Attribute { name, regex } => (attribute(attributes, name), regex),
            Part::XmlId { regex } => (anchor.xml_id.clone(), regex),
            Part::Ancestor { regex, .. } => (ancestor.as_ref().and_then(|values| values[at].clone()), regex),
        };
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            return Err(KeyResult::Empty);
        };
        match regex {
            None => key.push_str(&value),
            Some(regex) => match regex.captures(&value).and_then(|c| c.get(1)) {
                Some(group) => key.push_str(group.as_str()),
                None => return Err(KeyResult::RegexMiss(value)),
            },
        }
    }
    if key.is_empty() {
        return Err(KeyResult::Empty);
    }
    if image_map::only_dots(&key) {
        return Err(KeyResult::OnlyDots(key));
    }
    Ok(key)
}

/// The attribute `name`, compared as the selector matcher compares
/// attribute names; of several spellings in other letter cases, the first
/// in byte order.
fn attribute(attributes: &HashMap<String, String>, name: &str) -> Option<String> {
    attributes
        .get(name)
        .or_else(|| {
            attributes
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                .min_by_key(|(k, _)| k.as_str())
                .map(|(_, v)| v)
        })
        .cloned()
}

/// The reads of one file, each element name read once.
struct FileReader<'c> {
    conn: &'c Connection,
    sf: i64,
    /// Each lowercased element name of the file, with its stored
    /// spellings.
    spellings: HashMap<String, Vec<String>>,
    elements: HashMap<String, Vec<Element>>,
    /// Per ancestor selector, the elements it matches.
    ancestors: HashMap<String, Matching>,
}

/// The elements an ancestor selector matches, as `(doc_order,
/// subtree_end, index)`, and the attributes of each, by index.
type Matching = (Vec<(i64, i64, i64)>, Vec<HashMap<String, String>>);

impl<'c> FileReader<'c> {
    fn new(conn: &'c Connection, sf: SourceFileId) -> Result<Self, IrError> {
        let mut spellings: HashMap<String, Vec<String>> = HashMap::new();
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT element_name FROM nodes INDEXED BY idx_nodes_source_element_name \
             WHERE source_file_id = ?1 AND element_name IS NOT NULL",
        )?;
        for name in stmt.query_map(params![sf.0], |r| r.get::<_, String>(0))? {
            let name = name?;
            spellings.entry(name.to_ascii_lowercase()).or_default().push(name);
        }
        for names in spellings.values_mut() {
            names.sort();
        }
        Ok(FileReader {
            conn,
            sf: sf.0,
            spellings,
            elements: HashMap::new(),
            ancestors: HashMap::new(),
        })
    }

    /// The `subtree_end` of the file's root, `None` for a file with no
    /// nodes.
    fn root_end(&self) -> Result<Option<i64>, IrError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT subtree_end FROM nodes \
             WHERE source_file_id = ?1 AND parent_id IS NULL AND kind = 'element'",
        )?;
        let mut rows = stmt.query(params![self.sf])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }

    /// Every element named `name` in any letter case, in document order.
    fn elements(&mut self, name: &str) -> Result<Vec<Element>, IrError> {
        let lower = name.to_ascii_lowercase();
        if let Some(found) = self.elements.get(&lower) {
            return Ok(found.clone());
        }
        let mut out = Vec::new();
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, doc_order, subtree_end, xml_id, xml_id_collision, durable_id FROM nodes \
             INDEXED BY idx_nodes_source_element_doc_order \
             WHERE source_file_id = ?1 AND element_name = ?2 ORDER BY doc_order",
        )?;
        for spelling in self.spellings.get(&lower).map(Vec::as_slice).unwrap_or_default() {
            let rows = stmt.query_map(params![self.sf, spelling], |r| {
                let xml_id: Option<String> = r.get(3)?;
                let collision: i64 = r.get(4)?;
                Ok(Element {
                    id: r.get(0)?,
                    doc_order: r.get(1)?,
                    subtree_end: r.get(2)?,
                    xml_id: match (xml_id, collision) {
                        // A duplicate is stored with a `__dup{n}` suffix.
                        (Some(id), n) if n > 0 => {
                            Some(id.rsplit_once("__dup").map_or(id.as_str(), |(orig, _)| orig).to_string())
                        }
                        (id, _) => id,
                    },
                    durable_id: r.get(5)?,
                    stream_root: None,
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        out.sort_by_key(|e| e.doc_order);
        self.elements.insert(lower, out.clone());
        Ok(out)
    }

    /// The stream containers named `names`, as `(doc_order, subtree_end,
    /// id)` ascending by start.
    fn containers(&mut self, names: &[String]) -> Result<Vec<(i64, i64, i64)>, IrError> {
        let mut out = Vec::new();
        for name in names {
            out.extend(self.elements(name)?.iter().map(|e| (e.doc_order, e.subtree_end, e.id)));
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    fn attributes(&self, node: i64) -> Result<HashMap<String, String>, IrError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT name, value FROM attributes WHERE node_id = ?1")?;
        let rows = stmt.query_map(params![node], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// For each of `positions` (ascending), the attribute `name` of the
    /// innermost enclosing element `selector` (`text`) matches; one sweep.
    fn ancestor_values(
        &mut self,
        text: &str,
        selector: &ParsedSelector,
        name: &str,
        positions: &[i64],
    ) -> Result<Vec<Option<String>>, IrError> {
        if !self.ancestors.contains_key(text) {
            let (mut intervals, mut attributes) = (Vec::new(), Vec::new());
            for element in self.elements(selector.element())? {
                let facts = NodeFacts::new(selector.element(), self.attributes(element.id)?, HashSet::new());
                if selector_match::matches(selector, &facts) {
                    intervals.push((element.doc_order, element.subtree_end, attributes.len() as i64));
                    attributes.push(facts.attributes);
                }
            }
            self.ancestors.insert(text.to_string(), (intervals, attributes));
        }
        let (intervals, attributes) = &self.ancestors[text];
        Ok(innermost(intervals, positions)
            .into_iter()
            .map(|found| found.and_then(|(_, _, i)| attribute(&attributes[i as usize], name)))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::innermost;

    #[test]
    fn test_innermost_finds_the_nearest_enclosing_interval() {
        // [0, 10] holds [2, 5] and [6, 9]; [12, 14] stands alone.
        let intervals = [(0, 10, 1), (2, 5, 2), (6, 9, 3), (12, 14, 4)];
        let found: Vec<Option<i64>> = innermost(&intervals, &[0, 1, 3, 5, 6, 7, 10, 11, 13, 15])
            .iter()
            .map(|f| f.map(|(_, _, id)| id))
            .collect();
        assert_eq!(
            found,
            [
                None,
                Some(1),
                Some(2),
                Some(2),
                Some(1),
                Some(3),
                Some(1),
                None,
                Some(4),
                None
            ]
        );
    }
}
