//! The values of the project's search dimensions in the searched views:
//! per value its region, per dimension its valued entities for placement
//! ([`DimensionValues::values_at`]). The semantics are in
//! `docs/architecture/search-index.md` ("Dimension values"). Query-time
//! data, read from the nodes; never part of the index.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use rusqlite::{Connection, OptionalExtension};

use super::error::{settle, Clock, Stop};
use super::search::Interrupt;
use super::sets::{file_order, has_ancestor_rule, open_above, read_child, set_entities, ChildRange, Ranges};
use super::SearchError;
use crate::ir::search_dimensions::{normalise_value, Dimension, DimensionId};
use crate::ir::search_profile::SearchProfile;
use crate::ir::search_result_sets::{source_xml_id, Label};
use crate::ir::{IrDb, IrError, ViewId};

/// The most characters of a value that are read.
const VALUE_CHARS: usize = 4000;

/// The characters of a capped value that [`CappedValue`] reports.
const PREFIX_CHARS: usize = 100;

/// A set of `doc_order`s in one file as sorted, disjoint intervals with
/// inclusive ends, no two touching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region(Vec<(i64, i64)>);

/// Appends `interval` to `merged`, which is sorted by start, coalescing it
/// into the last interval when they overlap or touch.
fn push_merged(merged: &mut Vec<(i64, i64)>, (start, end): (i64, i64)) {
    match merged.last_mut() {
        Some(last) if start <= last.1.saturating_add(1) => last.1 = last.1.max(end),
        _ => merged.push((start, end)),
    }
}

impl Region {
    /// The region covering `intervals` (inclusive ends, any order, any
    /// overlap): sorted, then overlapping and touching ones coalesced.
    pub fn new(mut intervals: Vec<(i64, i64)>) -> Self {
        intervals.sort_unstable();
        let mut merged = Vec::with_capacity(intervals.len());
        for interval in intervals {
            push_merged(&mut merged, interval);
        }
        Region(merged)
    }

    pub fn intervals(&self) -> &[(i64, i64)] {
        &self.0
    }

    /// Every `doc_order` of either region: a merge of the two lists.
    pub fn union(&self, other: &Region) -> Region {
        let (mut i, mut j) = (0, 0);
        let mut out = Vec::with_capacity(self.0.len() + other.0.len());
        while i < self.0.len() || j < other.0.len() {
            let take_self = j == other.0.len() || (i < self.0.len() && self.0[i] <= other.0[j]);
            let next = if take_self {
                i += 1;
                self.0[i - 1]
            } else {
                j += 1;
                other.0[j - 1]
            };
            push_merged(&mut out, next);
        }
        Region(out)
    }

    /// Every `doc_order` of any of `regions`: all intervals sorted and
    /// coalesced once.
    pub fn union_all<'r>(regions: impl IntoIterator<Item = &'r Region>) -> Region {
        Region::new(regions.into_iter().flat_map(|r| r.0.iter().copied()).collect())
    }

    /// Every `doc_order` of both regions: a sweep over the two lists.
    pub fn intersection(&self, other: &Region) -> Region {
        let (mut i, mut j) = (0, 0);
        let mut out = Vec::new();
        while i < self.0.len() && j < other.0.len() {
            let (a, b) = (self.0[i], other.0[j]);
            let (start, end) = (a.0.max(b.0), a.1.min(b.1));
            if start <= end {
                out.push((start, end));
            }
            if a.1 < b.1 {
                i += 1;
            } else {
                j += 1;
            }
        }
        Region(out)
    }

    /// The regions share a `doc_order`: the sweep of
    /// [`Self::intersection`], stopping at the first.
    pub fn intersects(&self, other: &Region) -> bool {
        let (mut i, mut j) = (0, 0);
        while i < self.0.len() && j < other.0.len() {
            let (a, b) = (self.0[i], other.0[j]);
            if a.0.max(b.0) <= a.1.min(b.1) {
                return true;
            }
            if a.1 < b.1 {
                i += 1;
            } else {
                j += 1;
            }
        }
        false
    }

    /// Every `doc_order` of a file.
    pub(super) fn whole() -> Region {
        Region(vec![(i64::MIN, i64::MAX)])
    }

    /// The region holds a `doc_order` of `[first, last]`.
    pub(super) fn meets(&self, first: i64, last: i64) -> bool {
        let next = self.0.partition_point(|&(start, _)| start <= last);
        next.checked_sub(1).is_some_and(|i| self.0[i].1 >= first)
    }

    /// The region holds `at`.
    pub fn contains(&self, at: i64) -> bool {
        self.meets(at, at)
    }

    /// The region holds some but not all of `[first, last]`: an interval
    /// starts in `(first, last]`, or contains `first` and ends before
    /// `last`. This is `Ranges::splits` only when no two intervals overlap
    /// or touch; a region is a point set, so adjacent or nested entities of
    /// one value coalesce and hold the range together.
    pub fn splits(&self, first: i64, last: i64) -> bool {
        let next = self.0.partition_point(|&(start, _)| start <= first);
        self.0.get(next).is_some_and(|&(start, _)| start <= last)
            || next.checked_sub(1).is_some_and(|i| self.0[i].1 >= first && self.0[i].1 < last)
    }
}

/// One value of a dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    /// The normalised value.
    pub value: String,
    /// What readers see: the dimension's display label for the value, else
    /// the value.
    pub label: String,
    /// Per file (source file id), where an entity with this value lies.
    pub regions: BTreeMap<i64, Region>,
}

/// One file's entities that have a value, nested as in the document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Placement {
    ranges: Ranges,
    /// The position in [`DimensionValues::values`] of each range's value.
    values: Vec<usize>,
}

/// The values of one dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DimensionValues {
    pub id: DimensionId,
    /// In view order, then the view's file display order, then document
    /// order of first occurrence.
    pub values: Vec<Value>,
    /// Per file, the entities that have a value; an entity with none is
    /// not in it.
    placement: BTreeMap<i64, Placement>,
}

#[cfg(test)]
impl DimensionValues {
    /// A dimension of `values` with no entity placed, for tests of what
    /// reads only the values.
    pub(super) fn of(id: DimensionId, values: Vec<Value>) -> Self {
        Self { id, values, placement: BTreeMap::new() }
    }
}

impl DimensionValues {
    /// Fills `out` with the values a point lies in: the position in
    /// [`Self::values`] of every value with an entity of `file` containing
    /// `doc_order`, innermost entity first, each value once. An entity with
    /// no value is skipped, so a point inside one still lies in the
    /// entities around it. `out` is cleared first.
    pub fn values_at(&self, file: i64, doc_order: i64, out: &mut Vec<usize>) {
        self.values_over(file, std::slice::from_ref(&doc_order), out);
    }

    /// The positions of the values the points `at` (`doc_order`s) lie in,
    /// each once, in the order first met. `out` is cleared first.
    pub fn values_over(&self, file: i64, at: &[i64], out: &mut Vec<usize>) {
        out.clear();
        let Some(p) = self.placement.get(&file) else {
            return;
        };
        for &doc_order in at {
            for i in p.ranges.containing(doc_order) {
                let value = p.values[i];
                if !out.contains(&value) {
                    out.push(value);
                }
            }
        }
    }

    /// An entity of `file` that has a value starts or ends inside
    /// `[first, last]` (in `doc_order`): the values its points lie in can
    /// differ, so a range without such a boundary lies in exactly
    /// `values_at(file, first)`.
    pub(super) fn splits(&self, file: i64, first: i64, last: i64) -> bool {
        self.placement.get(&file).is_some_and(|p| p.ranges.splits(first, last))
    }
}

/// The positions in `dimension`'s values of the values an entity of one of
/// `files` (source file ids) has, in value order.
pub fn values_in_files(dimension: &DimensionValues, files: &[i64]) -> Vec<usize> {
    dimension
        .values
        .iter()
        .enumerate()
        .filter(|(_, v)| files.iter().any(|f| v.regions.contains_key(f)))
        .map(|(i, _)| i)
        .collect()
}

/// A value of the built-in View dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewValue {
    pub view: ViewId,
    pub label: String,
    /// The view's files (source file ids) in display order: `sort_index`,
    /// then file id.
    pub files: Vec<i64>,
}

/// A value that was longer than [`VALUE_CHARS`] and is used cut to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CappedValue {
    pub dimension: DimensionId,
    /// The first characters of the value used.
    pub prefix: String,
}

/// A display label whose value no entity of its dimension has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedLabel {
    pub dimension: DimensionId,
    /// The display label's normalised value.
    pub value: String,
}

/// The values of the searched views' View dimension and of the project's
/// dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectValues {
    /// The given views, in the given order.
    pub views: Vec<ViewValue>,
    /// One per dimension, in the order given.
    pub dimensions: Vec<DimensionValues>,
    /// The values cut to the read limit, per dimension in value order.
    pub capped: Vec<CappedValue>,
    /// The display labels no entity has, per dimension in configured order.
    pub unused_labels: Vec<UnusedLabel>,
}

/// The values of `dimensions` in the files of `views` (in view order).
/// `None` when `deadline` passes first. A view id given twice is refused.
pub fn load_dimension_values(
    conn: &Connection,
    views: &[ViewId],
    dimensions: &[Dimension],
    deadline: Option<Instant>,
) -> Result<Option<ProjectValues>, SearchError> {
    let _interrupt = deadline.map(|d| Interrupt::install(conn, d));
    settle(load(conn, views, dimensions, &mut Clock::new(deadline)))
}

fn load(
    conn: &Connection,
    views: &[ViewId],
    dimensions: &[Dimension],
    clock: &mut Clock,
) -> Result<ProjectValues, Stop> {
    clock.check()?;
    if let Some(i) = (1..views.len()).find(|&i| views[..i].contains(&views[i])) {
        return Err(IrError::InvalidConfig(format!("view id {} is given twice", views[i].0)).into());
    }

    // Each file once, in view order, then the view's display order.
    let mut view_values = Vec::with_capacity(views.len());
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    for &view in views {
        let label = conn
            .query_row("SELECT label FROM views WHERE id = ?1", [view.0], |r| r.get(0))
            .optional()?
            .ok_or_else(|| IrError::InvalidConfig(format!("unknown view id {}", view.0)))?;
        let mut in_view: Vec<(i64, i64)> = file_order(conn, view)?
            .into_iter()
            .map(|(file, sort_index)| (sort_index, file))
            .collect();
        in_view.sort_unstable();
        let mut in_order = Vec::with_capacity(in_view.len());
        for (_, file) in in_view {
            clock.tick()?;
            in_order.push(file);
            if seen.insert(file) {
                files.push(file);
            }
        }
        view_values.push(ViewValue { view, label, files: in_order });
    }
    let whole_files: BTreeMap<i64, (i64, i64)> = files.iter().map(|&file| (file, (i64::MIN, i64::MAX))).collect();

    let profile = if dimensions.iter().any(|d| matches!(d.condition.label, Some(Label::Child(_)))) {
        Some(IrDb::get_search_profile_in_conn(conn)?)
    } else {
        None
    };
    let mut project = ProjectValues {
        views: view_values,
        dimensions: Vec::with_capacity(dimensions.len()),
        capped: Vec::new(),
        unused_labels: Vec::new(),
    };
    for dimension in dimensions {
        let loaded = load_dimension(conn, dimension, profile.as_ref(), &files, &whole_files, clock)?;
        project.dimensions.push(loaded.values);
        project.capped.extend(loaded.capped);
        project.unused_labels.extend(loaded.unused_labels);
    }
    Ok(project)
}

/// An entity of a dimension: its file, node and `doc_order` range.
struct Found {
    file: i64,
    node: i64,
    start: i64,
    end: i64,
}

/// A value while its entities are read.
struct Pending {
    value: String,
    label: String,
    intervals: BTreeMap<i64, Vec<(i64, i64)>>,
    /// An entity's value was cut to [`VALUE_CHARS`].
    capped: bool,
}

/// What reading one dimension yields.
struct Loaded {
    values: DimensionValues,
    capped: Vec<CappedValue>,
    unused_labels: Vec<UnusedLabel>,
}

/// An entity's label text, cut to [`VALUE_CHARS`].
struct Read {
    text: String,
    capped: bool,
}

impl Read {
    /// `text` cut to [`VALUE_CHARS`] characters; `capped` also when the
    /// reader stopped there.
    fn new(mut text: String, capped: bool) -> Self {
        let cut = text.char_indices().nth(VALUE_CHARS).map(|(at, _)| at);
        if let Some(at) = cut {
            text.truncate(at);
        }
        Read { text, capped: capped || cut.is_some() }
    }
}

fn load_dimension(
    conn: &Connection,
    dimension: &Dimension,
    profile: Option<&SearchProfile>,
    files: &[i64],
    whole_files: &BTreeMap<i64, (i64, i64)>,
    clock: &mut Clock,
) -> Result<Loaded, Stop> {
    let label = dimension
        .condition
        .label
        .as_ref()
        .expect("a dimension is validated to have a label source");
    let mut out = DimensionValues {
        id: dimension.id.clone(),
        values: Vec::new(),
        placement: BTreeMap::new(),
    };
    let by_file = set_entities(conn, &dimension.condition, whole_files, clock)?;
    let mut found = Vec::new();
    for file in files {
        for (node, start, end) in by_file.get(file).into_iter().flat_map(|r| r.iter()) {
            clock.tick()?;
            found.push(Found { file: *file, node, start, end });
        }
    }

    let shown: HashMap<String, &str> = dimension
        .display_labels
        .iter()
        .map(|d| (normalise_value(&d.value).into_owned(), d.label.as_str()))
        .collect();
    let mut position: HashMap<String, usize> = HashMap::new();
    let mut pending: Vec<Pending> = Vec::new();
    for (f, read) in found.iter().zip(read_labels(conn, profile, &found, label, clock)?) {
        clock.tick()?;
        let Some(read) = read else { continue };
        let value = normalise_value(&read.text);
        if value.is_empty() {
            continue;
        }
        let at = match position.get(value.as_ref()) {
            Some(&at) => at,
            None => {
                let value = value.into_owned();
                let at = pending.len();
                position.insert(value.clone(), at);
                pending.push(Pending {
                    label: shown.get(&value).map_or(&value[..], |l| l).to_string(),
                    value,
                    intervals: BTreeMap::new(),
                    capped: false,
                });
                at
            }
        };
        pending[at].capped |= read.capped;
        pending[at].intervals.entry(f.file).or_default().push((f.start, f.end));
        let placement = out.placement.entry(f.file).or_default();
        placement.ranges.push(f.node, f.start, f.end);
        placement.values.push(at);
    }
    for placement in out.placement.values_mut() {
        placement.ranges.shed_nodes();
    }
    let capped = pending
        .iter()
        .filter(|p| p.capped)
        .map(|p| CappedValue {
            dimension: dimension.id.clone(),
            prefix: p.value.chars().take(PREFIX_CHARS).collect(),
        })
        .collect();
    let unused_labels = dimension
        .display_labels
        .iter()
        .map(|d| normalise_value(&d.value))
        .filter(|v| !position.contains_key(v.as_ref()))
        .map(|v| UnusedLabel { dimension: dimension.id.clone(), value: v.into_owned() })
        .collect();
    out.values = pending
        .into_iter()
        .map(|p| Value {
            value: p.value,
            label: p.label,
            regions: p.intervals.into_iter().map(|(file, list)| (file, Region::new(list))).collect(),
        })
        .collect();
    Ok(Loaded { values: out, capped, unused_labels })
}

/// The label text of each of `found`, in order, cut to [`VALUE_CHARS`];
/// `None` where the entity has none. `profile` is set for a child label.
fn read_labels(
    conn: &Connection,
    profile: Option<&SearchProfile>,
    found: &[Found],
    label: &Label,
    clock: &mut Clock,
) -> Result<Vec<Option<Read>>, Stop> {
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let nodes = serde_json::to_string(&found.iter().map(|f| f.node).collect::<Vec<_>>()).expect("ints");
    match label {
        Label::Attribute(name) => {
            let mut read = attribute_values(conn, &nodes, found.len(), name, clock)?;
            Ok(found
                .iter()
                .map(|f| read.remove(&f.node).map(|text| Read::new(text, false)))
                .collect())
        }
        Label::Child(name) => {
            let profile = profile.expect("the profile is loaded for a child label");
            let children = first_children(conn, &nodes, name, clock)?;
            let ancestors = has_ancestor_rule(profile);
            // The names open above an entity, by its parent: siblings share
            // them.
            let mut open: HashMap<Option<i64>, Vec<String>> = HashMap::new();
            let mut texts = Vec::with_capacity(found.len());
            for f in found {
                clock.tick()?;
                let Some((parent, child)) = children.get(&f.node) else {
                    texts.push(None);
                    continue;
                };
                let names: &[String] = if ancestors {
                    if !open.contains_key(parent) {
                        open.insert(*parent, open_above(conn, f.node)?);
                    }
                    &open[parent]
                } else {
                    &[]
                };
                // One character more than is kept shows the value went on.
                let (text, more) = read_child(conn, profile, names, child, VALUE_CHARS + 1)?;
                texts.push(Some(Read::new(text, more)));
            }
            Ok(texts)
        }
    }
}

/// The first child element `name` of each entity (`nodes`, a JSON list of
/// node ids) with its parent, in one statement: an entity without such a
/// child is left out.
pub fn first_children(
    conn: &Connection,
    nodes: &str,
    name: &str,
    clock: &mut Clock,
) -> Result<HashMap<i64, (Option<i64>, ChildRange)>, Stop> {
    let mut stmt = conn.prepare_cached(
        "SELECT e.id, e.parent_id, c.source_file_id, c.doc_order, c.subtree_end \
         FROM json_each(?1) j \
         JOIN nodes e ON e.id = j.value \
         JOIN nodes c ON c.id = (SELECT id FROM nodes \
                                 WHERE parent_id = e.id AND element_name = ?2 \
                                 ORDER BY ordinal LIMIT 1)",
    )?;
    let mut rows = stmt.query(rusqlite::params![nodes, name])?;
    let mut out = HashMap::new();
    while let Some(r) = rows.next()? {
        clock.tick()?;
        out.insert(
            r.get(0)?,
            (r.get(1)?, ChildRange { file: r.get(2)?, start: r.get(3)?, end: r.get(4)? }),
        );
    }
    Ok(out)
}

/// The value of attribute `name` on each entity's node (`nodes`, a JSON list
/// of `count` node ids), in one statement: the nodes without the attribute
/// are left out.
fn attribute_values(
    conn: &Connection,
    nodes: &str,
    count: usize,
    name: &str,
    clock: &mut Clock,
) -> Result<HashMap<i64, String>, Stop> {
    let mut out = HashMap::with_capacity(count);
    if name == "xml:id" {
        let mut stmt = conn.prepare_cached(
            "SELECT n.id, n.xml_id, n.xml_id_collision FROM json_each(?1) j \
             JOIN nodes n ON n.id = j.value",
        )?;
        let mut rows = stmt.query([nodes])?;
        while let Some(r) = rows.next()? {
            clock.tick()?;
            if let Some(id) = source_xml_id(r.get(1)?, r.get(2)?) {
                out.insert(r.get(0)?, id);
            }
        }
    } else {
        let mut stmt = conn.prepare_cached(
            "SELECT a.node_id, a.value FROM json_each(?1) j \
             JOIN attributes a ON a.node_id = j.value AND a.name = ?2",
        )?;
        let mut rows = stmt.query(rusqlite::params![nodes, name])?;
        while let Some(r) = rows.next()? {
            clock.tick()?;
            out.insert(r.get(0)?, r.get(1)?);
        }
    }
    Ok(out)
}

/// The most values a filter dimension may have in the searched views.
pub const FILTER_VALUE_LIMIT: usize = 50;

/// A condition of the project's dimensions that readers would meet as a
/// broken filter or an ambiguous label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DimensionProblem {
    /// A filter dimension has more values in the searched views than
    /// readers can filter by.
    FilterDimensionTooLarge { dimension: String, count: usize },
    /// Two values of a dimension show the same label; `first` and `second`
    /// are the values, in value order.
    DuplicateShownLabel {
        dimension: String,
        label: String,
        first: String,
        second: String,
    },
}

impl std::fmt::Display for DimensionProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DimensionProblem::FilterDimensionTooLarge { dimension, count } => write!(
                f,
                "filter dimension '{dimension}' has {count} values in the searched views; \
                 a filter dimension may have at most {FILTER_VALUE_LIMIT}"
            ),
            DimensionProblem::DuplicateShownLabel { dimension, label, first, second } => write!(
                f,
                "dimension '{dimension}': the values {first:?} and {second:?} would both \
                 show the label {label:?}"
            ),
        }
    }
}

impl std::error::Error for DimensionProblem {}

/// Loading dimension values reads the nodes, never the search index, so
/// only the IR and SQLite failures can occur.
fn into_ir(e: SearchError) -> IrError {
    match e {
        SearchError::Ir(e) => e,
        SearchError::Sqlite(e) => IrError::Sqlite(e),
        SearchError::CorruptTermSet(_) | SearchError::EngineVersionMismatch => {
            unreachable!("loading dimension values does not read the search index")
        }
    }
}

/// [`problems_in`] the searched views.
pub fn dimension_problems(conn: &Connection, dimensions: &[Dimension]) -> Result<Vec<DimensionProblem>, IrError> {
    let searched = super::searched_views(conn).map_err(into_ir)?;
    problems_in(conn, &searched, dimensions)
}

/// The problems of `dimensions` in the files of `views`, per dimension in
/// order: a filter dimension over the limit, then each value whose shown
/// label an earlier value of the dimension already shows. Labels are
/// compared as [`normalise_value`] reads them.
fn problems_in(
    conn: &Connection,
    views: &[ViewId],
    dimensions: &[Dimension],
) -> Result<Vec<DimensionProblem>, IrError> {
    if dimensions.is_empty() {
        return Ok(Vec::new());
    }
    let loaded = load_dimension_values(conn, views, dimensions, None)
        .map_err(into_ir)?
        .expect("no deadline is set");
    let mut problems = Vec::new();
    for (dimension, values) in dimensions.iter().zip(&loaded.dimensions) {
        let id = dimension.id.as_str();
        if dimension.filter && values.values.len() > FILTER_VALUE_LIMIT {
            problems.push(DimensionProblem::FilterDimensionTooLarge {
                dimension: id.to_string(),
                count: values.values.len(),
            });
        }
        let mut shown: HashMap<Cow<'_, str>, &str> = HashMap::new();
        for value in &values.values {
            match shown.entry(normalise_value(&value.label)) {
                Entry::Occupied(first) => problems.push(DimensionProblem::DuplicateShownLabel {
                    dimension: id.to_string(),
                    label: first.key().to_string(),
                    first: first.get().to_string(),
                    second: value.value.clone(),
                }),
                Entry::Vacant(slot) => {
                    slot.insert(&value.value);
                }
            }
        }
    }
    Ok(problems)
}

/// [`problems_in`] the project's stored dimensions in the searched views;
/// with `published`, only those among them whose slug it lists.
pub fn project_dimension_problems(
    conn: &Connection,
    published: Option<&[String]>,
) -> Result<Vec<DimensionProblem>, IrError> {
    let dimensions = IrDb::get_search_dimensions_in_conn(conn)?;
    let searched = super::searched_views(conn).map_err(into_ir)?;
    let mut views = Vec::new();
    for (id, slug, _label) in crate::ir::db::list_views_with_slug_and_label_in_conn(conn)? {
        if searched.contains(&id) && published.is_none_or(|names| names.contains(&slug)) {
            views.push(id);
        }
    }
    problems_in(conn, &views, &dimensions)
}

/// A filter a view's view-scoped search offers whose dimension has no
/// value in the view: readers are offered no such filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedFilterWithoutValue {
    pub view: String,
    pub dimension: String,
}

impl std::fmt::Display for ScopedFilterWithoutValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "view '{}': the view-scoped search offers filter '{}', which has no value in the view",
            self.view, self.dimension
        )
    }
}

/// Per searched view with a view-scoped search, in view order, each filter
/// it offers whose dimension has no value in the view's files.
pub fn scoped_filters_without_values(conn: &Connection) -> Result<Vec<ScopedFilterWithoutValue>, IrError> {
    let dimensions = IrDb::get_search_dimensions_in_conn(conn)?;
    let searched = super::searched_views(conn).map_err(into_ir)?;
    let mut out = Vec::new();
    for (id, slug, _label) in crate::ir::db::list_views_with_slug_and_label_in_conn(conn)? {
        if !searched.contains(&id) || crate::ir::view_config::resolve_search_scoped_label(conn, id)?.is_none() {
            continue;
        }
        let offered = crate::ir::view_config::resolve_search_scoped_filters(conn, id)?;
        let named: Vec<Dimension> = offered
            .iter()
            .filter_map(|o| dimensions.iter().find(|d| d.id == *o).cloned())
            .collect();
        if named.is_empty() {
            continue;
        }
        let loaded = load_dimension_values(conn, &[id], &named, None)
            .map_err(into_ir)?
            .expect("no deadline is set");
        for values in loaded.dimensions.iter().filter(|v| v.values.is_empty()) {
            out.push(ScopedFilterWithoutValue {
                view: slug.clone(),
                dimension: values.id.as_str().to_string(),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic generator, so a failure repeats.
    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: i64) -> i64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) % n as u64) as i64
        }

        fn intervals(&mut self) -> Vec<(i64, i64)> {
            (0..self.below(8))
                .map(|_| {
                    let start = self.below(40);
                    (start, start + self.below(8))
                })
                .collect()
        }
    }

    fn points(intervals: &[(i64, i64)]) -> Vec<bool> {
        let mut held = vec![false; 60];
        for &(start, end) in intervals {
            for at in start..=end {
                held[at as usize] = true;
            }
        }
        held
    }

    fn holds(region: &Region) -> Vec<bool> {
        points(region.intervals())
    }

    #[test]
    fn region_operations_agree_with_point_sets() {
        let mut rng = Lcg(7);
        for _ in 0..500 {
            let (a_list, b_list) = (rng.intervals(), rng.intervals());
            let (a, b) = (Region::new(a_list.clone()), Region::new(b_list.clone()));
            let (pa, pb) = (points(&a_list), points(&b_list));
            assert_eq!(holds(&a), pa);
            assert!(a.intervals().windows(2).all(|w| w[0].1 + 1 < w[1].0));
            let either: Vec<bool> = pa.iter().zip(&pb).map(|(x, y)| *x || *y).collect();
            let both: Vec<bool> = pa.iter().zip(&pb).map(|(x, y)| *x && *y).collect();
            assert_eq!(holds(&a.union(&b)), either);
            let merged = a.union(&b);
            assert!(merged.intervals().windows(2).all(|w| w[0].1 + 1 < w[1].0));
            assert_eq!(merged, Region::new([a_list.clone(), b_list.clone()].concat()));
            let c_list = rng.intervals();
            let c = Region::new(c_list.clone());
            let all: Vec<bool> = either.iter().zip(points(&c_list)).map(|(x, y)| *x || y).collect();
            let union_all = Region::union_all([&a, &b, &c]);
            assert_eq!(holds(&union_all), all);
            assert_eq!(union_all, a.union(&b).union(&c));
            assert_eq!(holds(&a.intersection(&b)), both);
            for at in 0..60 {
                assert_eq!(a.contains(at), pa[at as usize]);
            }
            for first in 0..50 {
                for last in first..first + 6 {
                    let inside = (first..=last).filter(|&at| pa[at as usize]).count();
                    let total = (last - first + 1) as usize;
                    assert_eq!(
                        a.splits(first, last),
                        inside != 0 && inside != total,
                        "{a_list:?} splits [{first}, {last}]"
                    );
                }
            }
        }
    }
}
