//! Reader search queries: parsing is pure text; expansion and matching
//! read the built index.
//!
//! `parse` turns a query into query words, tokenized with the project
//! profile's character classes by the search-string engine's own tokenizer
//! and form functions. The syntax has `"…"` phrases, `\` escapes, a
//! trailing `*` prefix marker and a leading `*` suffix marker; both
//! together mark an infix. `expand` turns a query word into the index
//! terms it matches, reading the vocabulary;
//! `matching` finds each word's rows and, on demand, its occurrences in
//! given rows; `search` runs all three under one deadline; `landing`
//! resolves a landing URL's unit and hit to the marks the page draws;
//! `results` lists what the matched rows found, per view and listing, with
//! the snippets of the entries it shows (`snippets`) and, for a grouped
//! listing, its groups (`groups`); `dimensions` loads the values of the
//! project's search dimensions; `filter` compiles selections of their
//! values into the predicate that keeps rows and occurrences. See
//! `docs/src/datei/search-index.md`.

pub use datei_core::ir::search_query::*;

pub mod dimensions;
pub mod error;
pub mod expand;
pub mod filter;
pub mod groups;
pub mod landing;
pub mod matching;
pub mod results;
pub mod search;
pub mod sets;
pub mod snippets;

pub use dimensions::{
    dimension_problems, load_dimension_values, project_dimension_problems, scoped_filters_without_values,
    values_in_files, CappedValue, DimensionProblem, DimensionValues, ProjectValues, Region, ScopedFilterWithoutValue,
    UnusedLabel, Value, ViewValue, FILTER_VALUE_LIMIT,
};
pub use error::SearchError;
pub use expand::{expand_word, MatchKind, Term, Vocabulary, WordTerms, MAX_TERMS};
pub use filter::{Availability, Filter, FilterOptions, Selected, Selection};
pub use landing::{
    landing_marks, LandingMarks, LandingQuery, MarkRange, MarkedOccurrence, MAX_MARKED_OCCURRENCES, MAX_MARKED_RANGES,
};
pub use matching::{
    match_words, occurrences, searched_views, KeptOccurrences, MatchOutcome, MatchedRow, Occurrence, WordMatch,
};
pub use parse::parse;
pub use results::{
    results, unit_hits, CappedWord, Content, Entries, Entry, Group, GroupKey, GroupValue, Groups, Listing,
    ListingResults, Page, Results, Target, UnitRoute, UnknownTarget, ViewResults, GROUPS_PER_PAGE, OVERVIEW_ENTRIES,
    PAGE_ENTRIES, UNITS,
};
pub use search::{check_engine_version, search, SearchOutcome};
pub use snippets::{LinkTarget, Mark, Snippet, ELLIPSIS, PLACES_PER_SNIPPET};

#[cfg(test)]
mod tests;
