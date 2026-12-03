//! Filters: the selected values of the project's dimensions compiled into
//! the region of each file a search keeps, and the step that keeps a
//! word's matched rows and occurrences in it. The semantics are in
//! `docs/architecture/search-index.md` ("Filters").
//!
//! Reading occurrences reads row text and spans: keep it to the rows a
//! region boundary splits ([`Placement::Split`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Instant;

use rusqlite::Connection;

use super::dimensions::Region;
use super::error::{Clock, Stop};
use super::matching::{self, KeptOccurrences};
use super::sets::{spans, ROWS_PER_READ};
use super::{occurrences, Form, MatchedRow, ProjectValues, WordTerms};
use crate::ir::search_dimensions::DimensionId;
use crate::ir::ViewId;

/// The values of one dimension that are selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub dimension: DimensionId,
    pub values: Vec<String>,
}

/// Where a row's `doc_order` range lies against the kept region of its
/// file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Placement {
    /// Every `doc_order` of the range is kept.
    Inside,
    /// None is.
    Outside,
    /// Some are: the row's occurrences are told apart one by one.
    Split,
}

/// The region of each file that a search keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// A file absent here keeps nothing; a file present has a non-empty
    /// region.
    kept: HashMap<i64, Region>,
}

impl Filter {
    /// The filter of `selections` over the dimensions in `project`: per
    /// dimension, the union of the regions of every value selected for it
    /// (in one `Selection` or several), and the intersection of those over
    /// the dimensions with a selection. A dimension without a selected value
    /// does not restrict; `None` when none does. A selected value no entity
    /// has, and a dimension `project` does not hold, keep nothing.
    pub fn compile(project: &ProjectValues, selections: &[Selection]) -> Option<Filter> {
        Selected::new(project, &[], selections, None).expect("no deadline").filter()
    }

    /// Where `[first, last]` of `file` lies.
    pub(super) fn classify(&self, file: i64, first: i64, last: i64) -> Placement {
        match self.kept.get(&file) {
            None => Placement::Outside,
            Some(r) if r.splits(first, last) => Placement::Split,
            Some(r) if r.contains(first) => Placement::Inside,
            Some(_) => Placement::Outside,
        }
    }

    /// `file` has a kept region.
    pub(super) fn keeps_file(&self, file: i64) -> bool {
        self.kept.contains_key(&file)
    }

    /// `doc_order` `at` of `file` is kept.
    pub(super) fn keeps_at(&self, file: i64, at: i64) -> bool {
        self.kept.get(&file).is_some_and(|r| r.contains(at))
    }
}

/// The region of each file that one filter keeps; a file absent keeps
/// nothing.
type Kept = HashMap<i64, Region>;

/// The selections of a request, compiled once into the region each filter
/// with a selection keeps: the search's [`Filter`] and the
/// [`Availability`] of the options both read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selected {
    /// The View filter's, when views are selected: every file of a
    /// selected view, whole.
    views: Option<Kept>,
    /// Per dimension with a selection, in the order the selections name
    /// them: the union of its selected values' regions.
    dimensions: Vec<(DimensionId, Kept)>,
}

/// Which options of the filters a reader can select: per option, whether
/// it co-occurs with the selections of every other filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Availability {
    /// Per view of [`ProjectValues::views`], in order.
    pub views: Vec<bool>,
    /// Per filter dimension, in the order given.
    pub dimensions: Vec<FilterOptions>,
}

/// The options of one filter dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterOptions {
    pub dimension: DimensionId,
    /// Per value of the dimension in [`ProjectValues::dimensions`], in
    /// order; empty for a dimension `project` does not hold.
    pub available: Vec<bool>,
}

impl Selected {
    /// The regions `views` (the View filter's selection; none selects
    /// every view) and `selections` keep over `project`: per dimension the
    /// union of the regions of every value selected for it, in one
    /// `Selection` or several; a value no entity has and a dimension
    /// `project` does not hold keep nothing. `None` when `deadline` passes
    /// first.
    pub fn new(
        project: &ProjectValues,
        views: &[ViewId],
        selections: &[Selection],
        deadline: Option<Instant>,
    ) -> Option<Self> {
        Self::build(project, views, selections, &mut Clock::new(deadline)).ok()
    }

    fn build(
        project: &ProjectValues,
        views: &[ViewId],
        selections: &[Selection],
        clock: &mut Clock,
    ) -> Result<Self, Stop> {
        let mut by_view = None;
        if !views.is_empty() {
            let mut files = Kept::new();
            for v in project.views.iter().filter(|v| views.contains(&v.view)) {
                for &file in &v.files {
                    clock.tick()?;
                    files.insert(file, Region::whole());
                }
            }
            by_view = Some(files);
        }
        let mut dimensions: Vec<(DimensionId, Vec<&str>)> = Vec::new();
        for s in selections.iter().filter(|s| !s.values.is_empty()) {
            let values = s.values.iter().map(String::as_str);
            match dimensions.iter_mut().find(|(id, _)| *id == s.dimension) {
                Some((_, chosen)) => chosen.extend(values),
                None => dimensions.push((s.dimension.clone(), values.collect())),
            }
        }
        let mut kept = Vec::with_capacity(dimensions.len());
        for (id, chosen) in dimensions {
            let regions = selected_regions(project, &id, &chosen, clock)?;
            kept.push((id, regions));
        }
        Ok(Self { views: by_view, dimensions: kept })
    }

    /// The filter a search runs with: the intersection of the dimensions'
    /// kept regions; `None` when no dimension has a selection. The View
    /// filter is not part of it: the selected views are the views searched.
    pub fn filter(&self) -> Option<Filter> {
        let mut clock = Clock::new(None);
        let mut kept: Option<Kept> = None;
        for (_, regions) in &self.dimensions {
            kept = meet(kept.as_ref(), Some(regions), &mut clock).expect("no deadline");
        }
        kept.map(|kept| Filter { kept })
    }

    /// The options of the View filter and of the `filters` (dimensions of
    /// `project`): an option is available when its region shares a
    /// `doc_order` with the region every other filter with a selection
    /// keeps — the intersection over those filters of their kept regions,
    /// a selected view keeping all of its files. A filter's own selection
    /// does not restrict its options. `None` when `deadline` passes first.
    pub fn availability(
        &self,
        project: &ProjectValues,
        filters: &[DimensionId],
        deadline: Option<Instant>,
    ) -> Option<Availability> {
        self.available(project, filters, &mut Clock::new(deadline)).ok()
    }

    fn available(
        &self,
        project: &ProjectValues,
        filters: &[DimensionId],
        clock: &mut Clock,
    ) -> Result<Availability, Stop> {
        // The filters with a selection, the View filter first; what all but
        // the i-th keep is the meet of what those before and those after it
        // keep.
        let kept: Vec<(Option<&DimensionId>, &Kept)> = self
            .views
            .iter()
            .map(|k| (None, k))
            .chain(self.dimensions.iter().map(|(id, k)| (Some(id), k)))
            .collect();
        let mut before: Vec<Option<Kept>> = vec![None];
        for (_, k) in &kept {
            let next = meet(before.last().expect("one").as_ref(), Some(k), clock)?;
            before.push(next);
        }
        let mut after: Vec<Option<Kept>> = vec![None];
        for (_, k) in kept.iter().rev() {
            let next = meet(after.last().expect("one").as_ref(), Some(k), clock)?;
            after.push(next);
        }
        after.reverse();
        let others = |own: Option<Option<&DimensionId>>, clock: &mut Clock| -> Result<Option<Kept>, Stop> {
            match own.and_then(|own| kept.iter().position(|(of, _)| *of == own)) {
                Some(i) => meet(before[i].as_ref(), after[i + 1].as_ref(), clock),
                None => Ok(before[kept.len()].clone()),
            }
        };

        let views_kept = others(Some(None), clock)?;
        let mut views = Vec::with_capacity(project.views.len());
        for v in &project.views {
            clock.tick()?;
            views.push(match &views_kept {
                None => true,
                Some(region) => v.files.iter().any(|f| region.contains_key(f)),
            });
        }
        let mut dimensions = Vec::with_capacity(filters.len());
        for id in filters {
            let region = others(Some(Some(id)), clock)?;
            let mut available = Vec::new();
            if let Some(dimension) = project.dimensions.iter().find(|d| d.id == *id) {
                for value in &dimension.values {
                    let open = match &region {
                        None => true,
                        Some(region) => {
                            let mut open = false;
                            for (file, r) in &value.regions {
                                clock.tick()?;
                                if region.get(file).is_some_and(|k| k.intersects(r)) {
                                    open = true;
                                    break;
                                }
                            }
                            open
                        }
                    };
                    available.push(open);
                }
            }
            dimensions.push(FilterOptions { dimension: id.clone(), available });
        }
        Ok(Availability { views, dimensions })
    }
}

/// What both `a` and `b` keep, per file; `None` keeps every `doc_order`.
fn meet(a: Option<&Kept>, b: Option<&Kept>, clock: &mut Clock) -> Result<Option<Kept>, Stop> {
    match (a, b) {
        (None, None) => Ok(None),
        (Some(k), None) | (None, Some(k)) => Ok(Some(k.clone())),
        (Some(a), Some(b)) => {
            let mut both = Kept::new();
            for (file, r) in a {
                clock.tick()?;
                if let Some(other) = b.get(file) {
                    let shared = r.intersection(other);
                    if !shared.intervals().is_empty() {
                        both.insert(*file, shared);
                    }
                }
            }
            Ok(Some(both))
        }
    }
}

/// The union per file of the regions of the `chosen` values of the
/// dimension `id`; nothing for a dimension `project` does not hold.
fn selected_regions(
    project: &ProjectValues,
    id: &DimensionId,
    chosen: &[&str],
    clock: &mut Clock,
) -> Result<Kept, Stop> {
    let Some(dimension) = project.dimensions.iter().find(|d| d.id == *id) else {
        return Ok(Kept::new());
    };
    let chosen: HashSet<&str> = chosen.iter().copied().collect();
    let mut by_file: BTreeMap<i64, Vec<&Region>> = BTreeMap::new();
    for v in dimension.values.iter().filter(|v| chosen.contains(v.value.as_str())) {
        for (&file, region) in &v.regions {
            clock.tick()?;
            by_file.entry(file).or_default().push(region);
        }
    }
    Ok(by_file
        .into_iter()
        .map(|(file, regions)| (file, Region::union_all(regions)))
        .collect())
}

/// Each word's `found` rows under `filter`: a row inside the kept region
/// stays, one outside goes, and a row the region splits stays when one of
/// the word's occurrences in it has a token character in the region, with
/// those occurrences recorded on the row. `words` are the query words, in
/// the order of `found`.
pub(super) fn keep(
    conn: &Connection,
    form: Form,
    words: &[WordTerms],
    found: Vec<Vec<MatchedRow>>,
    filter: &Filter,
    deadline: Instant,
) -> Result<Vec<Vec<MatchedRow>>, Stop> {
    let mut clock = Clock::new(Some(deadline));
    let mut out = Vec::with_capacity(found.len());
    for (word, rows) in words.iter().zip(found) {
        let mut kept = Vec::new();
        let mut split = Vec::new();
        for r in rows {
            clock.tick()?;
            match filter.classify(r.file_id.0, r.doc_first, r.doc_last) {
                Placement::Inside => kept.push(r),
                Placement::Outside => {}
                Placement::Split => split.push(r),
            }
        }
        for chunk in split.chunks(ROWS_PER_READ) {
            clock.check()?;
            let ids: BTreeSet<i64> = chunk.iter().map(|r| r.row_id).collect();
            let blobs = spans(conn, &ids, &mut clock)?;
            let ids: Vec<i64> = ids.into_iter().collect();
            let files: HashMap<i64, i64> = chunk.iter().map(|r| (r.row_id, r.file_id.0)).collect();
            let mut by_row: HashMap<i64, Vec<(usize, usize)>> = HashMap::new();
            for o in occurrences(conn, form, word, &ids)? {
                clock.tick()?;
                let file = files[&o.row_id];
                if blobs[&o.row_id]
                    .spans_for(form)
                    .text_nodes(o.first, o.last)
                    .into_iter()
                    .any(|at| filter.keeps_at(file, at))
                {
                    by_row.entry(o.row_id).or_default().push((o.first, o.last));
                }
            }
            for r in chunk {
                // A row without a kept occurrence has nothing left to count.
                let Some(at) = by_row.remove(&r.row_id) else {
                    continue;
                };
                let tokens = blobs[&r.row_id].spans_for(form).tokens();
                let ends_row = at.iter().any(|&(_, last)| matching::ends_row(last, tokens));
                kept.push(MatchedRow { kept: Some(KeptOccurrences { at, ends_row }), ..r.clone() });
            }
        }
        kept.sort_by_key(|r| r.row_id);
        out.push(kept);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(file: i64, intervals: &[(i64, i64)]) -> Filter {
        Filter {
            kept: HashMap::from([(file, Region::new(intervals.to_vec()))]),
        }
    }

    #[test]
    fn a_range_is_inside_outside_or_split_by_the_kept_region() {
        let f = filter(1, &[(10, 20), (30, 40)]);
        assert_eq!(f.classify(1, 12, 18), Placement::Inside);
        assert_eq!(f.classify(1, 21, 29), Placement::Outside);
        assert_eq!(f.classify(1, 18, 25), Placement::Split);
        assert_eq!(f.classify(1, 15, 35), Placement::Split);
        assert_eq!(f.classify(1, 5, 10), Placement::Split);
        assert_eq!(f.classify(2, 12, 18), Placement::Outside);
    }

    #[test]
    fn a_passed_deadline_stops_the_first_row() {
        use crate::ir::{SourceFileId, ViewId};
        let row = MatchedRow {
            row_id: 1,
            view_id: ViewId(1),
            file_id: SourceFileId(1),
            segment_seq: 0,
            unit: 0,
            last_unit: 0,
            ancestor_mask: 0,
            doc_first: 12,
            doc_last: 18,
            kept: None,
            match_ends_row: true,
        };
        let word = WordTerms {
            tokens: Vec::new(),
            matched: 0,
            used: 0,
            case_sensitive: false,
        };
        // No tables: the deadline stops the loop before any is read.
        let conn = Connection::open_in_memory().expect("open");
        let kept = keep(
            &conn,
            Form::Normalized,
            &[word],
            vec![vec![row]],
            &filter(1, &[(10, 20)]),
            Instant::now(),
        );
        assert!(matches!(kept, Err(Stop::Deadline)));
    }

    use crate::ir::search_query::dimensions::{DimensionValues, Value, ViewValue};

    /// A value lying in `file` over `intervals`.
    fn value(name: &str, at: &[(i64, &[(i64, i64)])]) -> Value {
        Value {
            value: name.into(),
            label: name.into(),
            regions: at
                .iter()
                .map(|(file, intervals)| (*file, Region::new(intervals.to_vec())))
                .collect(),
        }
    }

    fn id(name: &str) -> DimensionId {
        DimensionId::try_from(name.to_string()).unwrap()
    }

    fn select(dimension: &str, values: &[&str]) -> Selection {
        Selection {
            dimension: id(dimension),
            values: values.iter().map(|v| v.to_string()).collect(),
        }
    }

    /// Two views of one file each; witnesses as whole files, books inside.
    fn bibles() -> ProjectValues {
        ProjectValues {
            views: vec![
                ViewValue { view: ViewId(1), label: "A".into(), files: vec![1] },
                ViewValue { view: ViewId(2), label: "B".into(), files: vec![2] },
            ],
            dimensions: vec![
                DimensionValues::of(
                    id("wit"),
                    vec![value("1553", &[(1, &[(0, 100)])]), value("1726", &[(2, &[(0, 100)])])],
                ),
                DimensionValues::of(
                    id("book"),
                    vec![
                        value("GEN", &[(1, &[(1, 50)]), (2, &[(1, 50)])]),
                        value("EXO", &[(1, &[(51, 99)])]),
                    ],
                ),
            ],
            capped: Vec::new(),
            unused_labels: Vec::new(),
        }
    }

    /// An [`Availability`] by position: per view, per filter per value.
    #[derive(Debug, PartialEq, Eq)]
    struct Open {
        views: Vec<bool>,
        dimensions: Vec<Vec<bool>>,
    }

    fn availability(
        project: &ProjectValues,
        filters: &[DimensionId],
        views: &[ViewId],
        s: &[Selection],
        deadline: Option<Instant>,
    ) -> Option<Open> {
        let a = Selected::new(project, views, s, deadline)?.availability(project, filters, deadline)?;
        assert!(a.dimensions.iter().zip(filters).all(|(o, id)| o.dimension == *id));
        Some(Open {
            views: a.views,
            dimensions: a.dimensions.into_iter().map(|o| o.available).collect(),
        })
    }

    /// Every dimension of `project` a filter.
    fn open(project: &ProjectValues, views: &[ViewId], s: &[Selection]) -> Open {
        let filters: Vec<DimensionId> = project.dimensions.iter().map(|d| d.id.clone()).collect();
        availability(project, &filters, views, s, None).unwrap()
    }

    #[test]
    fn without_a_selection_every_option_is_available() {
        let a = open(&bibles(), &[], &[]);
        assert_eq!(a.views, [true, true]);
        assert_eq!(a.dimensions, [vec![true, true], vec![true, true]]);
    }

    #[test]
    fn an_option_is_available_when_it_co_occurs_with_the_other_selections() {
        let p = bibles();
        // Witness 1726 lacks Exodus; its own options stay open.
        let a = open(&p, &[], &[select("wit", &["1726"])]);
        assert_eq!(a.dimensions[1], [true, false]);
        assert_eq!(a.dimensions[0], [true, true]);
        assert_eq!(a.views, [false, true]);
        // Exodus only in 1553.
        let a = open(&p, &[], &[select("book", &["EXO"])]);
        assert_eq!(a.dimensions[0], [true, false]);
        // Within a filter, OR: both witnesses keep Genesis and Exodus open.
        let a = open(&p, &[], &[select("wit", &["1553", "1726"])]);
        assert_eq!(a.dimensions[1], [true, true]);
        // The View filter keeps its views' files.
        let a = open(&p, &[ViewId(2)], &[]);
        assert_eq!(a.dimensions[0], [false, true]);
        assert_eq!(a.dimensions[1], [true, false]);
        assert_eq!(a.views, [true, true], "its own selection does not restrict it");
    }

    #[test]
    fn availability_is_joint_not_pairwise() {
        // One file: a over [0, 10], b over [5, 15], c over [11, 20]. With a
        // and c selected, b meets each of them but not both together, and
        // nothing is kept: every option of b is unavailable.
        let mut p = bibles();
        p.dimensions = vec![
            DimensionValues::of(id("x"), vec![value("a", &[(1, &[(0, 10)])])]),
            DimensionValues::of(id("y"), vec![value("b", &[(1, &[(5, 15)])])]),
            DimensionValues::of(id("z"), vec![value("c", &[(1, &[(11, 20)])])]),
        ];
        let a = open(&p, &[], &[select("x", &["a"]), select("z", &["c"])]);
        assert_eq!(a.dimensions[1], [false]);
        // Pairwise, b would be available: it meets a and it meets c.
        let with_a = open(&p, &[], &[select("x", &["a"])]);
        let with_c = open(&p, &[], &[select("z", &["c"])]);
        assert_eq!((with_a.dimensions[1][0], with_c.dimensions[1][0]), (true, true));
    }

    #[test]
    fn a_contradictory_selection_stays_unavailable_for_the_others() {
        // Exodus with 1726 keeps nothing: each is unavailable to the other.
        let a = open(&bibles(), &[], &[select("wit", &["1726"]), select("book", &["EXO"])]);
        assert_eq!(a.dimensions[0], [true, false]);
        assert_eq!(a.dimensions[1], [true, false]);
    }

    #[test]
    fn a_passed_deadline_gives_no_availability() {
        assert_eq!(
            availability(&bibles(), &[id("wit")], &[ViewId(1)], &[], Some(Instant::now())),
            None
        );
    }

    #[test]
    fn only_the_filters_given_are_answered_and_every_selection_restricts_them() {
        let a = availability(&bibles(), &[id("book")], &[], &[select("wit", &["1726"])], None).unwrap();
        assert_eq!(a.dimensions, [vec![true, false]]);
        // A filter `project` does not hold has no options.
        let a = availability(&bibles(), &[id("nope")], &[], &[], None).unwrap();
        assert_eq!(a.dimensions, [Vec::<bool>::new()]);
    }

    #[test]
    fn a_view_and_a_dimension_restrict_jointly_and_a_shared_file_counts_for_both_views() {
        let mut p = bibles();
        // File 1 is in both views.
        p.views[1].files.push(1);
        // View A (file 1 only) and book GEN: witness 1553 lies there, 1726
        // in file 2, outside view A.
        let a = open(&p, &[ViewId(1)], &[select("book", &["GEN"])]);
        assert_eq!(a.dimensions[0], [true, false]);
        // Exodus lies only in file 1, which view B shares: both views stay
        // open for it.
        let a = open(&p, &[], &[select("book", &["EXO"])]);
        assert_eq!(a.views, [true, true]);
    }

    #[test]
    fn regions_intersect_on_a_shared_doc_order_only() {
        let r = |i: &[(i64, i64)]| Region::new(i.to_vec());
        assert!(r(&[(0, 5)]).intersects(&r(&[(5, 9)])));
        assert!(!r(&[(0, 4)]).intersects(&r(&[(5, 9)])));
        assert!(!r(&[(0, 4), (10, 12)]).intersects(&r(&[(5, 9), (13, 20)])));
        assert!(r(&[(0, 4), (10, 12)]).intersects(&r(&[(5, 9), (12, 20)])));
        assert!(!r(&[]).intersects(&Region::whole()));
        assert!(Region::whole().intersects(&r(&[(i64::MAX, i64::MAX)])));
    }

    #[test]
    #[ignore = "measurement: cargo test --release -- --ignored availability_of_three"]
    fn availability_of_three_filters_of_fifty_values() {
        // 2,000 files; three filters of 50 values, each value in every
        // 50th file over ten entities.
        let dimension = |name: &str, shift: i64| {
            let values = (0..50)
                .map(|v| Value {
                    value: format!("{name}{v}"),
                    label: format!("{name}{v}"),
                    regions: (0..2000)
                        .filter(|f| f % 50 == v)
                        .map(|f| {
                            let at = (0..10).map(|e| (e * 100 + shift, e * 100 + shift + 60)).collect();
                            (f, Region::new(at))
                        })
                        .collect(),
                })
                .collect();
            DimensionValues::of(id(name), values)
        };
        let mut p = bibles();
        p.dimensions = vec![dimension("a", 0), dimension("b", 20), dimension("c", 40)];
        let selections = [
            select("a", &["a1", "a2", "a3"]),
            select("b", &["b1", "b2"]),
            select("c", &["c1"]),
        ];
        let start = Instant::now();
        let runs = 100;
        for _ in 0..runs {
            open(&p, &[], &selections);
        }
        eprintln!("availability: {:?} per request", start.elapsed() / runs);
    }
}
