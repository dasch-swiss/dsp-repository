//! The finder's free-text chips, answered for one reading request: what each
//! finds in the view, the union of the units found, and why none could be
//! answered when the request failed as a whole.

use std::collections::BTreeSet;

use crate::presenter::search_service::ChipHits;

/// Why no chip could be answered at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipNotice {
    /// The edition has no full-text search.
    NoSearch,
    /// The search could not start within its budget.
    Busy,
    /// The search failed.
    Failed,
}

/// What a request's chips do to the finder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChipOutcome {
    /// The positions of the units the chips find, the union of those of the
    /// answered chips; `None` when the request has no chips.
    pub units: Option<BTreeSet<usize>>,
    /// One answer per chip, in the order added; empty without chips and
    /// when `notice` says the request failed as a whole.
    pub answers: Vec<ChipHits>,
    pub notice: Option<ChipNotice>,
}

impl ChipOutcome {
    /// No chips: the finder is not narrowed.
    pub fn none() -> Self {
        Self::default()
    }

    /// No unit found, for `notice`; no chip was searched.
    pub fn failed(notice: ChipNotice) -> Self {
        ChipOutcome {
            units: Some(BTreeSet::new()),
            answers: Vec::new(),
            notice: Some(notice),
        }
    }

    /// The outcome of the chips' answers, in the order added.
    pub fn of(answers: Vec<ChipHits>) -> Self {
        let units = answers
            .iter()
            .filter_map(|answer| match answer {
                ChipHits::Units(found) => Some(found),
                ChipHits::TooBroad | ChipHits::NotInTime => None,
            })
            .flatten()
            .copied()
            .collect();
        ChipOutcome { units: Some(units), answers, notice: None }
    }

    /// Whether some searched chip could not be answered.
    pub fn any_unanswered(&self) -> bool {
        self.answers.iter().any(|answer| !matches!(answer, ChipHits::Units(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(of: &[usize]) -> ChipHits {
        ChipHits::Units(of.iter().copied().collect())
    }

    #[test]
    fn the_answered_chips_units_are_united_and_the_rest_are_kept_as_answered() {
        let answers = vec![units(&[3, 1]), ChipHits::TooBroad, units(&[1, 7]), ChipHits::NotInTime];
        let outcome = ChipOutcome::of(answers.clone());
        assert_eq!(outcome.units, Some([1, 3, 7].into()));
        assert_eq!(outcome.answers, answers);
        assert!(outcome.any_unanswered());
        assert_eq!(outcome.notice, None);
    }

    #[test]
    fn chips_that_all_fail_find_no_unit() {
        let outcome = ChipOutcome::of(vec![ChipHits::TooBroad, ChipHits::NotInTime]);
        assert_eq!(outcome.units, Some(BTreeSet::new()));
        assert!(outcome.any_unanswered());
    }

    #[test]
    fn a_failed_request_searched_no_chip() {
        let outcome = ChipOutcome::failed(ChipNotice::Busy);
        assert_eq!(outcome.units, Some(BTreeSet::new()));
        assert!(outcome.answers.is_empty());
        assert!(!outcome.any_unanswered());
    }
}
