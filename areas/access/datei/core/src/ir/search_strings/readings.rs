//! Enumeration of the readings of a segment under a cap. The order is in
//! `docs/src/datei/search-index.md` ("Readings"); the implementation:
//!
//! - `Flat` lists the points of a segment by pre-order id, without leaves.
//! - `enumerate` emits uniform, then coverage, then lexicographic selections into `Emitted`, which
//!   skips duplicates.
//! - `flatten` reads the pieces of one selection.

use std::collections::HashSet;

use super::chars::Target;

/// Pre-order index of a variant point over the whole tree.
pub type PointId = usize;

/// Called with each selection; returning `false` stops the walk.
type Visit<'a> = dyn FnMut(&[(PointId, usize)]) -> bool + 'a;

/// A leaf of a segment: a slice of a text node, an attribute value standing
/// for source text, or a token break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece {
    Text {
        /// Index of the node in the walked file.
        node: usize,
        /// Byte range into the node's text.
        start: usize,
        end: usize,
        /// Scalar offset of `start` in the node's text.
        char_offset: u32,
        /// The interned ancestor set of the node.
        set: u32,
        /// The token sequences the slice belongs to.
        target: Target,
    },
    /// The `id`th value the walker holds for the open segment, with the
    /// source text it stands for and the sequence it enters.
    Value { id: usize },
    /// Ends a token in the sequences `target` names.
    Break { target: Target },
}

/// A piece, or a variant point.
pub enum Item {
    Leaf(Piece),
    Point(Point),
}

/// A variant point: one or more readings, each a sequence of items.
pub struct Point {
    pub readings: Vec<Vec<Item>>,
}

/// The reading index taken by each reachable point, in document order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Selection(Vec<(PointId, usize)>);

impl Selection {
    /// The `(point, reading index)` pairs in document order.
    pub fn choices(&self) -> &[(PointId, usize)] {
        &self.0
    }
}

/// The result of [`enumerate`].
pub struct Enumeration {
    pub selections: Vec<Selection>,
    /// All combinations of the segment, saturating at `u64::MAX`.
    pub total: u64,
    /// More combinations exist than `selections` holds.
    pub capped: bool,
}

/// The combinations of a segment: a point sums over its readings, a
/// sequence multiplies over the points directly in it. Saturating.
pub fn combinations(items: &[Item]) -> u64 {
    items.iter().fold(1u64, |acc, item| match item {
        Item::Leaf(_) => acc,
        Item::Point(p) => {
            acc.saturating_mul(p.readings.iter().fold(0u64, |sum, r| sum.saturating_add(combinations(r))))
        }
    })
}

/// At most `cap` selections of the segment: uniform, coverage, then
/// lexicographic.
pub fn enumerate(items: &[Item], cap: usize) -> Enumeration {
    if !items.iter().any(|item| matches!(item, Item::Point(_))) {
        return Enumeration {
            selections: vec![Selection(Vec::new())],
            total: 1,
            capped: false,
        };
    }
    let flat = Flat::build(items);
    let mut out = Emitted::default();

    // Uniform strings.
    let max_readings = flat.points.iter().map(|p| p.readings.len()).max();
    for k in 0..max_readings.unwrap_or(1) {
        if out.full(cap) {
            break;
        }
        let choice: Vec<usize> = flat.points.iter().map(|p| k.min(p.readings.len() - 1)).collect();
        out.push(flat.derive(&choice));
    }

    // Coverage strings.
    for (id, point) in flat.points.iter().enumerate() {
        for reading in 0..point.readings.len() {
            if out.full(cap) {
                break;
            }
            if out.taken.contains(&(id, reading)) {
                continue;
            }
            let mut choice = vec![0; flat.points.len()];
            choice[id] = reading;
            let mut up = point.parent;
            while let Some((parent, parent_reading)) = up {
                choice[parent] = parent_reading;
                up = flat.points[parent].parent;
            }
            out.push(flat.derive(&choice));
        }
    }

    // Remaining combinations, lexicographic.
    if !out.full(cap) {
        flat.lexicographic(&mut |sel| {
            out.push(Selection(sel.to_vec()));
            !out.full(cap)
        });
    }

    let total = combinations(items);
    let capped = total > out.selections.len() as u64;
    Enumeration { selections: out.selections, total, capped }
}

/// The leaves of the segment under `sel`, in document order.
pub fn flatten<'a>(items: &'a [Item], sel: &Selection) -> Vec<&'a Piece> {
    let mut out = Vec::new();
    walk(items, sel, &mut 0, &mut out);
    out
}

fn walk<'a>(items: &'a [Item], sel: &Selection, counter: &mut PointId, out: &mut Vec<&'a Piece>) {
    for item in items {
        match item {
            Item::Leaf(leaf) => out.push(leaf),
            Item::Point(p) => {
                let id = *counter;
                *counter += 1;
                let chosen = sel.0.binary_search_by_key(&id, |&(pid, _)| pid).map(|i| sel.0[i].1).ok();
                for (j, reading) in p.readings.iter().enumerate() {
                    if Some(j) == chosen {
                        walk(reading, sel, counter, out);
                    } else {
                        *counter += count_points(reading);
                    }
                }
            }
        }
    }
}

fn count_points(items: &[Item]) -> usize {
    items
        .iter()
        .map(|item| match item {
            Item::Leaf(_) => 0,
            Item::Point(p) => 1 + p.readings.iter().map(|r| count_points(r)).sum::<usize>(),
        })
        .sum()
}

#[derive(Default)]
struct Emitted {
    selections: Vec<Selection>,
    seen: HashSet<Selection>,
    taken: HashSet<(PointId, usize)>,
}

impl Emitted {
    fn full(&self, cap: usize) -> bool {
        self.selections.len() >= cap
    }

    fn push(&mut self, sel: Selection) {
        if self.seen.insert(sel.clone()) {
            self.taken.extend(sel.0.iter().copied());
            self.selections.push(sel);
        }
    }
}

struct FlatPoint {
    /// Per reading, the ids of the points directly in it.
    readings: Vec<Vec<PointId>>,
    /// The enclosing point and the reading of it that contains this one.
    parent: Option<(PointId, usize)>,
}

/// The points of a segment by id, without the leaves.
struct Flat {
    roots: Vec<PointId>,
    points: Vec<FlatPoint>,
}

impl Flat {
    fn build(items: &[Item]) -> Flat {
        let mut flat = Flat { roots: Vec::new(), points: Vec::new() };
        flat.roots = flat.add(items, None);
        flat
    }

    fn add(&mut self, items: &[Item], parent: Option<(PointId, usize)>) -> Vec<PointId> {
        let mut ids = Vec::new();
        for item in items {
            if let Item::Point(p) = item {
                let id = self.points.len();
                self.points.push(FlatPoint { readings: Vec::new(), parent });
                let readings = p.readings.iter().enumerate().map(|(j, r)| self.add(r, Some((id, j)))).collect();
                self.points[id].readings = readings;
                ids.push(id);
            }
        }
        ids
    }

    /// The selection of reachable points when point `i` takes `choice[i]`.
    fn derive(&self, choice: &[usize]) -> Selection {
        let mut sel = Vec::new();
        let mut pending: Vec<PointId> = self.roots.iter().rev().copied().collect();
        while let Some(id) = pending.pop() {
            sel.push((id, choice[id]));
            pending.extend(self.points[id].readings[choice[id]].iter().rev());
        }
        sel.sort_by_key(|&(id, _)| id);
        Selection(sel)
    }

    /// Calls `f` with every selection in lexicographic order until it
    /// returns `false`.
    fn lexicographic(&self, f: &mut Visit<'_>) {
        let pending: Vec<PointId> = self.roots.iter().rev().copied().collect();
        self.descend(pending, &mut Vec::new(), f);
    }

    fn descend(&self, mut pending: Vec<PointId>, sel: &mut Vec<(PointId, usize)>, f: &mut Visit<'_>) -> bool {
        let Some(id) = pending.pop() else {
            return f(sel);
        };
        for (j, reading) in self.points[id].readings.iter().enumerate() {
            sel.push((id, j));
            let mut next = pending.clone();
            next.extend(reading.iter().rev());
            if !self.descend(next, sel, f) {
                return false;
            }
            sel.pop();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::search_strings::READINGS_CAP;

    /// The words the tests' leaves stand for; a leaf's node is its index.
    const WORDS: [&str; 18] = [
        "x",
        "y",
        "1",
        "2",
        "3",
        "a",
        "b",
        "l",
        "der",
        "helt",
        "held",
        "die frouwe",
        "sprach",
        "b0",
        "b1",
        "c0",
        "c1",
        "c2",
    ];

    fn leaf(word: &str) -> Item {
        let node = WORDS
            .iter()
            .position(|w| *w == word)
            .unwrap_or_else(|| panic!("no word {word:?}"));
        Item::Leaf(Piece::Text {
            node,
            start: 0,
            end: 0,
            char_offset: 0,
            set: 0,
            target: Target::Both,
        })
    }

    fn point(readings: Vec<Vec<Item>>) -> Item {
        Item::Point(Point { readings })
    }

    fn two_way() -> Item {
        point(vec![vec![leaf("a")], vec![leaf("b")]])
    }

    fn picks(e: &Enumeration) -> Vec<Vec<usize>> {
        e.selections
            .iter()
            .map(|s| s.choices().iter().map(|&(_, j)| j).collect())
            .collect()
    }

    fn text(items: &[Item], e: &Enumeration) -> Vec<String> {
        e.selections
            .iter()
            .map(|s| {
                flatten(items, s)
                    .into_iter()
                    .map(|p| match *p {
                        Piece::Text { node, .. } => WORDS[node],
                        Piece::Value { .. } => "=",
                        Piece::Break { .. } => "|",
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    fn bits(n: usize, width: usize) -> Vec<usize> {
        (0..width).map(|i| (n >> (width - 1 - i)) & 1).collect()
    }

    #[test]
    fn g1_four_two_way_points_all_sixteen() {
        let items: Vec<Item> = (0..4).map(|_| two_way()).collect();
        let e = enumerate(&items, 16);
        let mut expected = vec![bits(0, 4), bits(15, 4)];
        expected.extend((1..15).map(|n| bits(n, 4)));
        assert_eq!(picks(&e), expected);
        assert_eq!(e.total, 16);
        assert!(!e.capped);
    }

    #[test]
    fn g2_five_two_way_points_capped() {
        let items: Vec<Item> = (0..5).map(|_| two_way()).collect();
        let e = enumerate(&items, 16);
        let mut expected = vec![bits(0, 5), bits(31, 5)];
        expected.extend((1..15).map(|n| bits(n, 5)));
        assert_eq!(picks(&e), expected);
        assert_eq!(e.total, 32);
        assert!(e.capped);
    }

    #[test]
    fn g3_three_way_point_in_reading_order() {
        let items = vec![
            leaf("x"),
            point(vec![vec![leaf("1")], vec![leaf("2")], vec![leaf("3")]]),
            leaf("y"),
        ];
        let e = enumerate(&items, 16);
        assert_eq!(text(&items, &e), ["x 1 y", "x 2 y", "x 3 y"]);
        assert_eq!(e.total, 3);
    }

    #[test]
    fn n_nested_point_counts_only_inside_its_reading() {
        let items = vec![
            point(vec![
                vec![leaf("der"), point(vec![vec![leaf("helt")], vec![leaf("held")]])],
                vec![leaf("die frouwe")],
            ]),
            leaf("sprach"),
        ];
        let e = enumerate(&items, 16);
        assert_eq!(e.total, 3);
        assert!(!e.capped);
        assert_eq!(text(&items, &e), ["der helt sprach", "die frouwe sprach", "der held sprach"]);
        assert_eq!(e.selections[1].choices(), &[(0, 1)]);
    }

    #[test]
    fn coverage_strings_precede_lexicographic_ones() {
        // A { [B{2}] | [C{3}] }, D{2}: uniform strings miss B's second and
        // C's first reading.
        let items = vec![
            point(vec![
                vec![point(vec![vec![leaf("b0")], vec![leaf("b1")]])],
                vec![point(vec![vec![leaf("c0")], vec![leaf("c1")], vec![leaf("c2")]])],
            ]),
            two_way(),
        ];
        let e = enumerate(&items, 16);
        assert_eq!(e.total, 10);
        assert_eq!(e.selections.len(), 10);
        assert_eq!(text(&items, &e)[..5], ["b0 a", "c1 b", "c2 b", "b1 a", "c0 a"]);
        let distinct: HashSet<_> = e.selections.iter().collect();
        assert_eq!(distinct.len(), 10);
    }

    #[test]
    fn every_reading_appears_when_readings_fit_the_cap() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n) as usize
        };
        fn tree(next: &mut dyn FnMut(u64) -> usize, depth: usize) -> Vec<Item> {
            (0..1 + next(3))
                .map(|_| {
                    let readings = (0..1 + next(3))
                        .map(|_| {
                            if depth == 0 && next(2) == 0 {
                                tree(next, depth + 1)
                            } else {
                                vec![leaf("l")]
                            }
                        })
                        .collect();
                    point(readings)
                })
                .collect()
        }
        for _ in 0..20 {
            let items = tree(&mut next, 0);
            let flat = Flat::build(&items);
            let readings: usize = flat.points.iter().map(|p| p.readings.len()).sum();
            if readings > READINGS_CAP {
                continue;
            }
            let e = enumerate(&items, READINGS_CAP);
            let taken: HashSet<(PointId, usize)> =
                e.selections.iter().flat_map(|s| s.choices().iter().copied()).collect();
            for (id, p) in flat.points.iter().enumerate() {
                for j in 0..p.readings.len() {
                    assert!(taken.contains(&(id, j)), "reading ({id},{j}) missing");
                }
            }
        }
    }

    #[test]
    fn saturating_total_and_capped_selections() {
        let items: Vec<Item> = (0..70).map(|_| two_way()).collect();
        assert_eq!(combinations(&items), u64::MAX);
        let e = enumerate(&items, 16);
        assert_eq!(e.selections.len(), 16);
        assert_eq!(e.total, u64::MAX);
        assert!(e.capped);
    }

    #[test]
    fn segment_without_points_has_one_empty_selection() {
        let items = vec![leaf("x")];
        let e = enumerate(&items, 16);
        assert_eq!(e.total, 1);
        assert_eq!(e.selections.len(), 1);
        assert_eq!(text(&items, &e), ["x"]);
    }
}
