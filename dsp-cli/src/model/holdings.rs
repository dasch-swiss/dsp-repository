//! Holdings: how many assets of each kind a server holds, per year.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};

use crate::diagnostic::Diagnostic;

/// The kinds the holdings are counted by, in output order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum HoldingsKind {
    /// Raster and vector images stored on the server.
    Images,
    Videos,
    Audios,
    /// Documents, texts and archives.
    TextFiles,
    /// Images that another IIIF server holds.
    ExternalImages,
}

impl HoldingsKind {
    pub const ALL: [Self; 5] = [
        Self::Images,
        Self::Videos,
        Self::Audios,
        Self::TextFiles,
        Self::ExternalImages,
    ];

    /// The name in JSON keys and in the `kind` column.
    pub fn key(self) -> &'static str {
        match self {
            Self::Images => "images",
            Self::Videos => "videos",
            Self::Audios => "audios",
            Self::TextFiles => "text_files",
            Self::ExternalImages => "external_images",
        }
    }
}

/// Numbers of assets per kind and year. The year is `None` where the server has no date.
pub type YearCounts = BTreeMap<(HoldingsKind, Option<i32>), u64>;

/// What the server counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HoldingsCounts {
    /// All triples on the server. They carry no date.
    pub triples: u64,
    /// Assets by the year in which their first version was created.
    pub arrived: YearCounts,
    /// Assets by the year in which they, or their resource, were deleted.
    pub deleted: YearCounts,
}

/// The assets of one kind in one year.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KindHoldings {
    /// Arrived in the year.
    pub new: u64,
    /// Held at the end of the year, or now for the current year.
    pub total: u64,
}

/// The assets of all kinds in one year, in the order of [`HoldingsKind::ALL`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoldingsYear {
    pub year: i32,
    pub kinds: [KindHoldings; HoldingsKind::ALL.len()],
}

impl HoldingsYear {
    /// A year in which the server held nothing.
    pub fn empty(year: i32) -> Self {
        Self { year, kinds: Default::default() }
    }

    /// Each kind with its numbers, in output order.
    pub fn iter(&self) -> impl Iterator<Item = (HoldingsKind, KindHoldings)> + '_ {
        HoldingsKind::ALL.into_iter().zip(self.kinds)
    }
}

/// The result of `dsp vre holdings report`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoldingsReport {
    pub triples: u64,
    pub counted_at: DateTime<Utc>,
    pub years: Vec<HoldingsYear>,
}

impl HoldingsCounts {
    /// Accumulate the counts into one entry per year, from the first arrival to `current_year`.
    ///
    /// Fails when a count cannot be placed in one of these years, or when more was deleted than had
    /// arrived: every total after it would be wrong without a sign of it.
    pub fn by_year(&self, current_year: i32) -> Result<Vec<HoldingsYear>, Diagnostic> {
        check_dated("arrived", &self.arrived)?;
        check_dated("were deleted", &self.deleted)?;

        let first_year = self.arrived.keys().filter_map(|(_, year)| *year).min();
        let years = first_year.unwrap_or(current_year + 1)..=current_year;
        for (_, year) in self.arrived.keys().chain(self.deleted.keys()) {
            if let Some(year) = year
                && !years.contains(year)
            {
                return Err(Diagnostic::ServerError(format!(
                    "the server dates an asset or a deletion to {year}, which is before the first arrival or in the future"
                )));
            }
        }

        let mut held = [0u64; HoldingsKind::ALL.len()];
        let mut result = Vec::new();
        for year in years {
            let mut entry = HoldingsYear::empty(year);
            for (i, kind) in HoldingsKind::ALL.into_iter().enumerate() {
                let count = |counts: &YearCounts| counts.get(&(kind, Some(year))).copied().unwrap_or(0);
                let (before, new, deleted) = (held[i], count(&self.arrived), count(&self.deleted));
                held[i] = before.checked_add(new).and_then(|n| n.checked_sub(deleted)).ok_or_else(|| {
                    Diagnostic::ServerError(format!(
                        "the server's counts of {} for {year} do not add up: {before} held before, {new} new, {deleted} deleted",
                        kind.key()
                    ))
                })?;
                entry.kinds[i] = KindHoldings { new, total: held[i] };
            }
            result.push(entry);
        }
        Ok(result)
    }
}

fn check_dated(what: &str, counts: &YearCounts) -> Result<(), Diagnostic> {
    let undated: u64 = counts
        .iter()
        .filter(|((_, year), _)| year.is_none())
        .map(|(_, n)| *n)
        .fold(0, u64::saturating_add);
    if undated == 0 {
        return Ok(());
    }
    Err(Diagnostic::ServerError(format!(
        "the server has no date for {undated} asset(s) that {what}, so they cannot be assigned to a year"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(entries: &[(HoldingsKind, i32, u64)]) -> YearCounts {
        entries.iter().map(|&(kind, year, n)| ((kind, Some(year)), n)).collect()
    }

    fn of(years: &[HoldingsYear], year: i32, kind: HoldingsKind) -> (u64, u64) {
        let entry = years.iter().find(|y| y.year == year).expect("year is present");
        let (_, h) = entry.iter().find(|(k, _)| *k == kind).expect("kind is present");
        (h.new, h.total)
    }

    #[test]
    fn a_deletion_lowers_totals_from_its_year_on() {
        let years = HoldingsCounts {
            triples: 0,
            arrived: counts(&[(HoldingsKind::Images, 2023, 10), (HoldingsKind::Images, 2025, 5)]),
            deleted: counts(&[(HoldingsKind::Images, 2025, 2)]),
        }
        .by_year(2026)
        .unwrap();

        assert_eq!(of(&years, 2023, HoldingsKind::Images), (10, 10));
        assert_eq!(of(&years, 2024, HoldingsKind::Images), (0, 10));
        assert_eq!(of(&years, 2025, HoldingsKind::Images), (5, 13));
        assert_eq!(of(&years, 2026, HoldingsKind::Images), (0, 13));
    }

    #[test]
    fn kinds_do_not_mix() {
        let years = HoldingsCounts {
            triples: 0,
            arrived: counts(&[(HoldingsKind::Images, 2026, 3), (HoldingsKind::ExternalImages, 2026, 4)]),
            deleted: YearCounts::new(),
        }
        .by_year(2026)
        .unwrap();

        assert_eq!(of(&years, 2026, HoldingsKind::Images), (3, 3));
        assert_eq!(of(&years, 2026, HoldingsKind::ExternalImages), (4, 4));
        assert_eq!(of(&years, 2026, HoldingsKind::Videos), (0, 0));
    }

    #[test]
    fn no_arrivals_gives_no_years() {
        assert_eq!(HoldingsCounts::default().by_year(2026).unwrap(), vec![]);
    }

    #[test]
    fn an_undated_arrival_or_deletion_is_an_error() {
        let undated: YearCounts = [((HoldingsKind::Audios, None), 7)].into();
        let dated = counts(&[(HoldingsKind::Audios, 2025, 9)]);
        for (arrived, deleted) in [(undated.clone(), YearCounts::new()), (dated, undated)] {
            let err = HoldingsCounts { triples: 0, arrived, deleted }.by_year(2026).unwrap_err();
            assert!(
                matches!(&err, Diagnostic::ServerError(m) if m.contains("7 asset(s)")),
                "{err:?}"
            );
        }
    }

    #[test]
    fn a_date_outside_the_years_shown_is_an_error() {
        let arrived = counts(&[(HoldingsKind::Videos, 2025, 1)]);
        let in_the_future = HoldingsCounts {
            triples: 0,
            arrived: counts(&[(HoldingsKind::Videos, 2025, 1), (HoldingsKind::Videos, 2027, 1)]),
            deleted: YearCounts::new(),
        };
        let before_the_first = HoldingsCounts {
            triples: 0,
            arrived,
            deleted: counts(&[(HoldingsKind::Videos, 2024, 1)]),
        };
        let without_arrivals = HoldingsCounts {
            triples: 0,
            arrived: YearCounts::new(),
            deleted: counts(&[(HoldingsKind::Videos, 2024, 1)]),
        };
        for counts in [in_the_future, before_the_first, without_arrivals] {
            assert!(matches!(counts.by_year(2026), Err(Diagnostic::ServerError(_))));
        }
    }

    #[test]
    fn more_deleted_than_held_is_an_error_naming_kind_and_year() {
        let err = HoldingsCounts {
            triples: 0,
            arrived: counts(&[(HoldingsKind::TextFiles, 2024, 1)]),
            deleted: counts(&[(HoldingsKind::TextFiles, 2025, 2)]),
        }
        .by_year(2026)
        .unwrap_err();
        assert!(
            matches!(&err, Diagnostic::ServerError(m) if m.contains("text_files") && m.contains("2025")),
            "{err:?}"
        );
    }
}
