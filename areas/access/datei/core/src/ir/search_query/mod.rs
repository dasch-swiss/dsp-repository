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
//! `docs/architecture/search-index.md`.

pub mod parse;
pub mod text;
pub use parse::parse;

/// An occurrence of a query word: its `search_segments` row and its first
/// and last token positions in the row, inclusive. Ordered by row, then
/// positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct OccurrenceId {
    pub row_id: i64,
    pub first: usize,
    pub last: usize,
}

/// The time one search may take; past it the search is too broad.
pub const BUDGET: std::time::Duration = std::time::Duration::from_secs(2);

/// Which comparison form the query searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Normalized,
    Diplomatic,
}

impl Form {
    /// The column of this form in `search_segments`, `search_fts` and the
    /// form's vocabulary (`search_vocab`, `search_norm_vocab`).
    pub fn column(self) -> &'static str {
        match self {
            Form::Normalized => "norm",
            Form::Diplomatic => "dipl",
        }
    }

    /// The column of this form's tokens with their case kept in
    /// `search_segments`.
    pub fn case_column(self) -> &'static str {
        match self {
            Form::Normalized => "norm_case",
            Form::Diplomatic => "case_forms",
        }
    }
}

/// Whether case distinguishes terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Insensitive,
    Sensitive,
}

/// The reader's search switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switches {
    pub form: Form,
    pub case: Case,
    /// The switch as given.
    pub fuzzy: bool,
}

impl Switches {
    /// Typo tolerance applies only to normalized, case-insensitive search.
    pub fn fuzzy_effective(&self) -> bool {
        self.fuzzy && self.form == Form::Normalized && self.case == Case::Insensitive
    }
}

/// Typo tolerance: a query word of at least [`TYPO_MIN_CHARS`] characters
/// matches terms within [`TYPO_SHORT_DISTANCE`] edits up to
/// [`TYPO_SHORT_MAX_CHARS`] characters and [`TYPO_LONG_DISTANCE`] above;
/// a transposition is one edit when [`TYPO_TRANSPOSITION`] is set.
pub const TYPO_MIN_CHARS: usize = 4;
pub const TYPO_SHORT_MAX_CHARS: usize = 7;
pub const TYPO_SHORT_DISTANCE: u8 = 1;
pub const TYPO_LONG_DISTANCE: u8 = 2;
pub const TYPO_TRANSPOSITION: bool = true;

/// The most characters a query may have.
pub const MAX_QUERY_CHARS: usize = 200;
/// The most words a query may have; words inside a phrase count.
pub const MAX_QUERY_WORDS: usize = 10;
/// The fewest characters a prefix or suffix token may have.
pub const MIN_WILDCARD_CHARS: usize = 2;
/// The fewest characters an infix token may have.
pub const MIN_INFIX_CHARS: usize = 3;

/// One token of a query word, in every form the matcher compares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryToken {
    /// NFC, as typed (escapes resolved, stripped characters removed).
    pub source: String,
    pub diplomatic: String,
    pub normalized: String,
    /// Normalized without case folding.
    pub normalized_case_kept: String,
}

/// A word or phrase of the query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryWord {
    /// At least one token.
    pub tokens: Vec<QueryToken>,
    /// Quoted, or typed as a word that splits into several tokens.
    pub phrase: bool,
    /// The first token is matched as a suffix.
    pub lead: bool,
    /// The last token is matched as a prefix. A one-token word with `lead`
    /// and `trail` is an infix.
    pub trail: bool,
}

impl QueryWord {
    /// The wildcard of the token at `i`: an infix for the only token of a
    /// word with `lead` and `trail`, else a suffix for the first token of a
    /// word with `lead`, else a prefix for the last token of a word with
    /// `trail`.
    pub fn wildcard_at(&self, i: usize) -> Option<Wildcard> {
        let last = i + 1 == self.tokens.len();
        match (self.lead && i == 0, self.trail && last) {
            (true, true) if self.tokens.len() == 1 => Some(Wildcard::Infix),
            (true, _) => Some(Wildcard::Suffix),
            (false, true) => Some(Wildcard::Prefix),
            (false, false) => None,
        }
    }
}

/// The kind of a wildcard token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wildcard {
    Prefix,
    Suffix,
    Infix,
}

impl Wildcard {
    /// The fewest characters a token of this kind may have.
    pub fn min_chars(self) -> usize {
        match self {
            Wildcard::Prefix | Wildcard::Suffix => MIN_WILDCARD_CHARS,
            Wildcard::Infix => MIN_INFIX_CHARS,
        }
    }
}

/// What the reader is told about a query; data, never an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// Blocking: more than [`MAX_QUERY_CHARS`] characters.
    TooLong,
    /// Blocking: more than [`MAX_QUERY_WORDS`] words.
    TooManyWords,
    /// Blocking: a wildcard token under `min` characters, [`MIN_WILDCARD_CHARS`]
    /// for a prefix or suffix and [`MIN_INFIX_CHARS`] for an infix.
    WildcardTooShort { kind: Wildcard, min: usize },
    /// Blocking: no word or standalone character in the query.
    NoTokenCharacter,
    /// The query runs; these characters are separators in this project, so
    /// they are not indexed.
    SeparatorsNotIndexed(Vec<char>),
}

/// A query that can run, with its informational notices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// At least one word.
    pub words: Vec<QueryWord>,
    pub notices: Vec<Notice>,
}

/// A parsed query, or the blocking notice that stops it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome {
    Query(Query),
    Blocked(Notice),
}
