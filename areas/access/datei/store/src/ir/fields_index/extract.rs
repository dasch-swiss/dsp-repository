//! The field values of a view's units: which elements a unit holds for each
//! field, what each element reads as, and the values left out because they
//! do not parse.

use std::collections::{HashMap, HashSet};

use regex::Regex;
use rusqlite::{Connection, ToSql};

use super::units::{units, Unit, ViewUnits};
use super::values::{date_range, parse_number};
use crate::ir::chunk_label_persist::element_label_text;
use crate::ir::chunk_labels::ordered_labels;
use crate::ir::fields::{FieldDef, FieldType, FieldValue};
use crate::ir::presence::present_in_range_sql;
use crate::ir::search_result_sets::{attr_clause, source_xml_id};
use crate::ir::view_config::resolve_whitespace_rules;
use crate::ir::{IrError, NodeId, ViewId};
use crate::processing::whitespace::WhitespaceRules;

/// The problems a build reports in full; the rest are counted.
pub const MAX_PROBLEMS: usize = 50;

/// One value of a field in a unit, as `field_values` holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub view_id: ViewId,
    pub root_node_id: NodeId,
    pub field_id: String,
    /// Document order of the value's first occurrence in the unit, from 0.
    pub seq: i64,
    /// As read, whitespace collapsed.
    pub value: String,
    /// Number, or the first day of a date range; `None` = open start.
    pub num_lo: Option<f64>,
    /// Number, or the last day of a date range; `None` = open end.
    pub num_hi: Option<f64>,
}

/// A value left out because it does not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub view: String,
    /// The unit's display position, from 1.
    pub position: usize,
    pub label: String,
    pub field: String,
    pub value: String,
}

/// The problems in order (view, unit position, field, value): the first
/// [`MAX_PROBLEMS`] and the number of the rest.
pub fn cap_problems(mut problems: Vec<Problem>) -> (Vec<Problem>, usize) {
    problems.sort_by(|a, b| (&a.view, a.position, &a.field, &a.value).cmp(&(&b.view, b.position, &b.field, &b.value)));
    let rest = problems.len().saturating_sub(MAX_PROBLEMS);
    problems.truncate(MAX_PROBLEMS);
    (problems, rest)
}

/// What the build reads of a view with fields: the values of every field in
/// every unit, and the values left out.
pub fn extract_view(
    conn: &Connection,
    view_id: ViewId,
    fields: &[FieldDef],
) -> Result<(Vec<Row>, Vec<Problem>), IrError> {
    let view_units = units(conn, view_id)?;
    let view: String = conn.query_row("SELECT name FROM views WHERE id = ?1", [view_id.0], |r| r.get(0))?;
    let spans = serde_json::to_string(
        &view_units
            .units
            .iter()
            .map(|u| [u.file, u.lo, u.hi, u.root.0])
            .collect::<Vec<_>>(),
    )?;
    let ctx = Context {
        conn,
        view_id,
        view_units: &view_units,
        spans: &spans,
        rules: resolve_whitespace_rules(conn, view_id)?,
    };
    let mut rows = Vec::new();
    let mut problems = Vec::new();
    if !view_units.units.is_empty() {
        for field in fields {
            field_values(&ctx, field, &mut rows, &mut problems)?;
        }
    }
    if !problems.is_empty() {
        let labels = ordered_labels(conn, view_id)?;
        for p in &mut problems {
            p.view.clone_from(&view);
            p.label.clone_from(&labels[p.position - 1]);
        }
    }
    Ok((rows, problems))
}

struct Context<'a> {
    conn: &'a Connection,
    view_id: ViewId,
    view_units: &'a ViewUnits,
    /// JSON list of `[file, lo, hi, unit root]`, one per unit.
    spans: &'a str,
    rules: WhitespaceRules,
}

/// An element a field matches, in one unit that holds it.
struct Match {
    unit: i64,
    node: i64,
    file: i64,
    doc_order: i64,
    xml_id: Option<String>,
    xml_id_collision: i64,
    /// The attributes the field reads, in the order of [`read_attributes`].
    attrs: Vec<Option<String>>,
}

/// What an element reads as.
#[derive(Clone)]
enum Reading {
    Value {
        text: String,
        lo: Option<f64>,
        hi: Option<f64>,
    },
    /// Does not parse; the value as read.
    Unparseable(String),
    /// No value, nothing to report.
    Nothing,
}

/// The attribute read in the matching statement: the value attribute (not
/// `xml:id`, which is a column of the node).
fn read_attributes(field: &FieldDef) -> Vec<&str> {
    match &field.value {
        FieldValue::Attribute(name) if name != "xml:id" => vec![name.as_str()],
        FieldValue::Attributes(names) => names.iter().map(String::as_str).collect(),
        _ => Vec::new(),
    }
}

fn field_values(
    ctx: &Context<'_>,
    field: &FieldDef,
    rows: &mut Vec<Row>,
    problems: &mut Vec<Problem>,
) -> Result<(), IrError> {
    let regex = field
        .regex
        .as_deref()
        .map(Regex::new)
        .transpose()
        .map_err(|e| IrError::InvalidConfig(format!("field {:?}: invalid regex: {e}", field.id)))?;
    let enclosers = match &field.condition.ancestor {
        Some(name) => Some(enclosers(ctx, name, field.condition.ancestor_attr.as_ref())?),
        None => None,
    };
    let mut found = matches(ctx, field)?;
    found.sort_by_key(|m| (m.unit, m.doc_order));

    let mut readings: HashMap<i64, Reading> = HashMap::new();
    let mut by_unit: HashMap<i64, Vec<&Match>> = HashMap::new();
    for m in &found {
        by_unit.entry(m.unit).or_default().push(m);
    }
    for unit in &ctx.view_units.units {
        let Some(in_unit) = by_unit.get(&unit.root.0) else {
            continue;
        };
        let mut seen: HashSet<(String, Option<u64>, Option<u64>)> = HashSet::new();
        let mut reported: HashSet<String> = HashSet::new();
        let mut seq = 0;
        for m in in_unit {
            if !unit.holds_header && ctx.view_units.in_header(m.file, m.doc_order) {
                continue;
            }
            if let Some(enclosers) = &enclosers {
                if !enclosers.encloses(m.file, m.doc_order) {
                    continue;
                }
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = readings.entry(m.node) {
                slot.insert(read(ctx, field, regex.as_ref(), m)?);
            }
            match &readings[&m.node] {
                Reading::Nothing => {}
                Reading::Unparseable(value) => {
                    if reported.insert(value.clone()) {
                        problems.push(problem(unit, field, value));
                    }
                }
                Reading::Value { text, lo, hi } => {
                    let key = (
                        if field.field_type == FieldType::Text {
                            text.clone()
                        } else {
                            String::new()
                        },
                        lo.map(bits),
                        hi.map(bits),
                    );
                    if seen.insert(key) {
                        rows.push(Row {
                            view_id: ctx.view_id,
                            root_node_id: unit.root,
                            field_id: field.id.clone(),
                            seq,
                            value: text.clone(),
                            num_lo: *lo,
                            num_hi: *hi,
                        });
                        seq += 1;
                    }
                }
            }
        }
    }
    Ok(())
}

/// `-0.0` and `0.0` are one value.
fn bits(n: f64) -> u64 {
    (n + 0.0).to_bits()
}

fn problem(unit: &Unit, field: &FieldDef, value: &str) -> Problem {
    Problem {
        view: String::new(),
        position: unit.position,
        label: String::new(),
        field: field.id.clone(),
        value: value.to_string(),
    }
}

/// Whitespace runs one space, none at either end.
fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the matched element reads as under `field`.
fn read(ctx: &Context<'_>, field: &FieldDef, regex: Option<&Regex>, m: &Match) -> Result<Reading, IrError> {
    let raw = match &field.value {
        FieldValue::Attributes(names) => return Ok(read_dates(names, &m.attrs, regex)),
        FieldValue::Attribute(name) if name == "xml:id" => source_xml_id(m.xml_id.clone(), m.xml_id_collision),
        FieldValue::Attribute(_) => m.attrs[0].clone(),
        FieldValue::Text => Some(element_label_text(ctx.conn, NodeId(m.node), &ctx.rules)?),
    };
    let Some(text) = raw.as_deref().and_then(|raw| refine(raw, regex)) else {
        return Ok(Reading::Nothing);
    };
    // A date field reads an attribute (`fields::FieldDef` refuses text).
    if let (FieldType::Date, FieldValue::Attribute(attribute)) = (field.field_type, &field.value) {
        return Ok(match date_range(attribute, &text) {
            Some((lo, hi)) => Reading::Value { text, lo, hi },
            None => Reading::Unparseable(text),
        });
    }
    if field.field_type == FieldType::Number {
        return Ok(match parse_number(&text) {
            Some(n) => Reading::Value { text, lo: Some(n), hi: Some(n) },
            None => Reading::Unparseable(text),
        });
    }
    Ok(Reading::Value { text, lo: None, hi: None })
}

/// `raw` with its whitespace collapsed and `regex` applied (capture group
/// 1, else the whole match); `None` when the regex does not match or
/// nothing is left.
fn refine(raw: &str, regex: Option<&Regex>) -> Option<String> {
    let mut text = collapse(raw);
    if let Some(regex) = regex {
        text = match regex.captures(&text) {
            Some(c) if regex.captures_len() > 1 => collapse(c.get(1).map_or("", |g| g.as_str())),
            Some(c) => collapse(c.get(0).map_or("", |g| g.as_str())),
            None => return None,
        };
    }
    (!text.is_empty()).then_some(text)
}

/// A date read from several attributes (`FieldValue::Attributes`): the
/// first value giving a start is the start, the first giving an end the end;
/// the values used, as read, joined by " – ". A present value that does not
/// parse makes the element unparseable.
fn read_dates(names: &[String], values: &[Option<String>], regex: Option<&Regex>) -> Reading {
    let (mut lo, mut hi, mut texts) = (None, None, Vec::<String>::new());
    for (name, raw) in names.iter().zip(values) {
        let Some(text) = raw.as_deref().and_then(|raw| refine(raw, regex)) else {
            continue;
        };
        let Some((start, end)) = date_range(name, &text) else {
            return Reading::Unparseable(text);
        };
        let mut used = false;
        if lo.is_none() && start.is_some() {
            lo = start;
            used = true;
        }
        if hi.is_none() && end.is_some() {
            hi = end;
            used = true;
        }
        if used && !texts.contains(&text) {
            texts.push(text);
        }
    }
    if texts.is_empty() {
        Reading::Nothing
    } else {
        Reading::Value { text: texts.join(" – "), lo, hi }
    }
}

/// The head of a statement naming as `c(unit, lo, hi, node)` each element
/// `?2` that overlaps a unit of `?1` (the JSON `[file, lo, hi, unit root]`
/// of [`Context::spans`]), once per unit. An overlapping element opens
/// inside the unit, a `doc_order` range of the unit, or opens before it and
/// is still open at its first position: then it is the last node before the
/// unit or one of that node's ancestors, found by walking up from it. Both
/// lookups are bounded by the unit, so a file holding many units is not
/// read from its start for each of them. Every join is a `CROSS JOIN`, which
/// SQLite never reorders: the units drive each lookup, where table
/// statistics can otherwise make the planner read all elements of the name
/// in the project and probe the units against each.
pub const OVERLAPPING_SQL: &str = "WITH RECURSIVE \
    s(file, lo, hi, unit) AS ( \
        SELECT value ->> 0, value ->> 1, value ->> 2, value ->> 3 FROM json_each(?1)), \
    up(lo, hi, unit, id, parent, element_name, subtree_end) AS ( \
        SELECT s.lo, s.hi, s.unit, b.id, b.parent_id, b.element_name, b.subtree_end FROM s \
        CROSS JOIN nodes b ON b.id = ( \
            SELECT p.id FROM nodes p INDEXED BY idx_nodes_source_doc_order \
            WHERE p.source_file_id = s.file AND p.doc_order < s.lo \
            ORDER BY p.doc_order DESC LIMIT 1) \
        UNION ALL \
        SELECT up.lo, up.hi, up.unit, a.id, a.parent_id, a.element_name, a.subtree_end FROM up \
        CROSS JOIN nodes a ON a.id = up.parent), \
    c(unit, lo, hi, node) AS ( \
        SELECT s.unit, s.lo, s.hi, n.id FROM s \
        CROSS JOIN nodes n INDEXED BY idx_nodes_source_element_doc_order \
          ON n.source_file_id = s.file AND n.element_name = ?2 \
         AND n.doc_order BETWEEN s.lo AND s.hi \
        UNION ALL \
        SELECT unit, lo, hi, id FROM up WHERE element_name = ?2 AND subtree_end >= lo) ";

/// The elements of `field`'s condition in each unit holding them (an
/// element belongs to every unit with a leaf of it), one statement for all
/// units, the attributes read in the same statement.
fn matches(ctx: &Context<'_>, field: &FieldDef) -> Result<Vec<Match>, IrError> {
    let condition = &field.condition;
    let (predicate, bound) = attr_clause(condition.attr.as_ref(), 3);
    let read = read_attributes(field);
    let first_name = 3 + bound.len();
    let columns: String = (0..read.len()).map(|i| format!(", v{i}.value")).collect();
    let joins: String = (0..read.len())
        .map(|i| {
            format!(
                " LEFT JOIN attributes v{i} ON v{i}.node_id = n.id AND v{i}.name = ?{}",
                first_name + i
            )
        })
        .collect();
    let present = present_in_range_sql("n", "c.lo", "c.hi");
    let mut stmt = ctx.conn.prepare_cached(&format!(
        "{OVERLAPPING_SQL}\
         SELECT c.unit, n.id, n.source_file_id, n.doc_order, n.xml_id, \
                n.xml_id_collision{columns} \
         FROM c CROSS JOIN nodes n ON n.id = c.node AND {present}{predicate}{joins}"
    ))?;
    let mut params: Vec<&dyn ToSql> = vec![&ctx.spans, &condition.element];
    params.extend(bound.iter().map(|b| b as &dyn ToSql));
    params.extend(read.iter().map(|name| name as &dyn ToSql));
    let mut rows = stmt.query(params.as_slice())?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let mut attrs = Vec::with_capacity(read.len());
        for i in 0..read.len() {
            attrs.push(r.get(6 + i)?);
        }
        out.push(Match {
            unit: r.get(0)?,
            node: r.get(1)?,
            file: r.get(2)?,
            doc_order: r.get(3)?,
            xml_id: r.get(4)?,
            xml_id_collision: r.get(5)?,
            attrs,
        });
    }
    Ok(out)
}

/// The ancestor elements of a field, per file, as the intervals that
/// strictly enclose an element.
struct Enclosers {
    /// Per file: the ancestors' `doc_order` starts ascending, and for each
    /// the largest end among it and the ancestors before it.
    by_file: HashMap<i64, (Vec<i64>, Vec<i64>)>,
}

impl Enclosers {
    /// An ancestor has `start < doc_order <= end`: the element lies in its
    /// subtree and is not the ancestor itself.
    fn encloses(&self, file: i64, doc_order: i64) -> bool {
        self.by_file.get(&file).is_some_and(|(starts, max_ends)| {
            let before = starts.partition_point(|&s| s < doc_order);
            before > 0 && max_ends[before - 1] >= doc_order
        })
    }
}

/// The elements `name` (carrying `attr`) overlapping any unit, in the files
/// of the units. An ancestor may lie outside the unit of the element it
/// encloses, but then it overlaps the unit.
fn enclosers(
    ctx: &Context<'_>,
    name: &str,
    attr: Option<&crate::ir::search_profile::AttrPredicate>,
) -> Result<Enclosers, IrError> {
    let (predicate, bound) = attr_clause(attr, 3);
    let mut stmt = ctx.conn.prepare_cached(&format!(
        "{OVERLAPPING_SQL}\
         SELECT n.source_file_id, n.id, n.doc_order, n.subtree_end \
         FROM c CROSS JOIN nodes n ON n.id = c.node{predicate}"
    ))?;
    let mut params: Vec<&dyn ToSql> = vec![&ctx.spans, &name];
    params.extend(bound.iter().map(|b| b as &dyn ToSql));
    let mut rows = stmt.query(params.as_slice())?;
    let mut seen: HashSet<i64> = HashSet::new();
    let mut found: HashMap<i64, Vec<(i64, i64)>> = HashMap::new();
    while let Some(r) = rows.next()? {
        if seen.insert(r.get(1)?) {
            found.entry(r.get(0)?).or_default().push((r.get(2)?, r.get(3)?));
        }
    }
    let by_file = found
        .into_iter()
        .map(|(file, mut intervals)| {
            intervals.sort_unstable();
            let mut max = i64::MIN;
            let max_ends = intervals
                .iter()
                .map(|&(_, end)| {
                    max = max.max(end);
                    max
                })
                .collect();
            (file, (intervals.iter().map(|&(s, _)| s).collect(), max_ends))
        })
        .collect();
    Ok(Enclosers { by_file })
}
