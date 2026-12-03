//! Term expansion: a query word's tokens become the index terms they match
//! in the column the switches select: `search_norm_vocab.norm` for the
//! normalized form, `search_vocab.dipl` for the diplomatic one.
//!
//! Per token: exact, a wildcard (prefix: the last token of a word with a
//! trailing `*`; suffix: the first token of a word with a leading `*`;
//! infix: the only token of a word with both) or typo-tolerant (normalized,
//! case-insensitive, outside phrases); then, when case-sensitive, only
//! terms with a vocabulary row whose case form matches are kept, with those
//! case forms; then each token's terms are capped at [`MAX_TERMS`].

use std::time::Instant;

use fst::{IntoStreamer, Streamer};
use levenshtein_automata::LevenshteinAutomatonBuilder;
use once_cell::sync::Lazy;
use rusqlite::{Connection, OptionalExtension};
use unicode_normalization::UnicodeNormalization;

use super::error::{settle, Clock, Stop};
use super::{
    Case, Form, QueryToken, QueryWord, SearchError, Switches, Wildcard, TYPO_LONG_DISTANCE, TYPO_MIN_CHARS,
    TYPO_SHORT_DISTANCE, TYPO_SHORT_MAX_CHARS, TYPO_TRANSPOSITION,
};

/// The most terms a query word expands to (REQ-5.12).
pub const MAX_TERMS: usize = 1_000;

/// The DFA builder for [`TYPO_SHORT_DISTANCE`], built once per process:
/// building one is far costlier than a DFA.
static SHORT_TYPOS: Lazy<LevenshteinAutomatonBuilder> =
    Lazy::new(|| LevenshteinAutomatonBuilder::new(TYPO_SHORT_DISTANCE, TYPO_TRANSPOSITION));
/// The DFA builder for [`TYPO_LONG_DISTANCE`], built once per process.
static LONG_TYPOS: Lazy<LevenshteinAutomatonBuilder> =
    Lazy::new(|| LevenshteinAutomatonBuilder::new(TYPO_LONG_DISTANCE, TYPO_TRANSPOSITION));

/// The read side of a built index's vocabulary: the term set of
/// `search_fst`, the normalized terms.
pub struct Vocabulary {
    terms: fst::Set<Vec<u8>>,
}

impl std::fmt::Debug for Vocabulary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vocabulary").field("terms", &self.terms.len()).finish()
    }
}

impl Vocabulary {
    /// Reads and verifies the term set; `None` when no index is built.
    pub fn load(conn: &Connection) -> Result<Option<Self>, SearchError> {
        let bytes: Option<Vec<u8>> = conn
            .query_row("SELECT bytes FROM search_fst WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        let terms = fst::Set::new(bytes).map_err(SearchError::CorruptTermSet)?;
        terms.as_fst().verify().map_err(SearchError::CorruptTermSet)?;
        // Prepares the builders before the first query needs them.
        Lazy::force(&SHORT_TYPOS);
        Lazy::force(&LONG_TYPOS);
        Ok(Some(Self { terms }))
    }
}

/// How a term matches its query token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchKind {
    /// The token's own form.
    Exact,
    /// Starts with the token's form.
    Prefix,
    /// Ends with the token's form.
    Suffix,
    /// Contains the token's form.
    Infix,
    /// Within the typo tolerance of the token's form.
    Approximate,
}

/// An index term a query token matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// The value of the selected column.
    pub term: String,
    pub kind: MatchKind,
    /// Tokens indexed under this term: `freq` summed over every vocabulary
    /// row with the term in the selected column.
    pub freq: i64,
    /// Under case-sensitive search, the term's vocabulary case forms that
    /// match the query token (at least one); empty otherwise.
    pub case_forms: Vec<String>,
}

/// The terms of a query word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordTerms {
    /// Per token of the word, in order: its terms by frequency descending,
    /// then term ascending. A token without terms matches nothing.
    pub tokens: Vec<Vec<Term>>,
    /// Terms found, before the cap, by the word's token with the most;
    /// one token's, so a phrase reports the token the cap applies to.
    pub matched: usize,
    /// That token's terms kept; below `matched` when the cap applied
    /// ("incomplete").
    pub used: usize,
    /// A row matches a token only through one of its terms'
    /// [`Term::case_forms`].
    pub case_sensitive: bool,
}

impl WordTerms {
    /// The cap dropped terms.
    pub fn incomplete(&self) -> bool {
        self.used < self.matched
    }
}

/// Expands `word` under `switches`: expand, verify case, cap. A word of
/// several tokens is a phrase, matched exactly but for a suffix first token
/// and a prefix last token; each token's terms are capped at
/// [`MAX_TERMS`]. `None` when `deadline` passed first; a word without
/// tokens has no terms.
pub fn expand_word(
    conn: &Connection,
    vocab: &Vocabulary,
    word: &QueryWord,
    switches: Switches,
    deadline: Option<Instant>,
) -> Result<Option<WordTerms>, SearchError> {
    settle(expand(conn, vocab, word, switches, deadline))
}

fn expand(
    conn: &Connection,
    vocab: &Vocabulary,
    word: &QueryWord,
    switches: Switches,
    deadline: Option<Instant>,
) -> Result<WordTerms, Stop> {
    let fuzzy = switches.fuzzy_effective() && !word.phrase;
    let mut tokens = Vec::with_capacity(word.tokens.len());
    let (mut matched, mut used) = (0, 0);
    for (i, token) in word.tokens.iter().enumerate() {
        let wildcard = word.wildcard_at(i);
        let mut terms = expand_token(conn, vocab, token, switches, wildcard, fuzzy, deadline)?;
        terms.sort_by(|a, b| b.freq.cmp(&a.freq).then_with(|| a.term.cmp(&b.term)));
        if terms.len() > matched {
            matched = terms.len();
            used = terms.len().min(MAX_TERMS);
        }
        terms.truncate(MAX_TERMS);
        tokens.push(terms);
    }
    Ok(WordTerms {
        tokens,
        matched,
        used,
        case_sensitive: switches.case == Case::Sensitive,
    })
}

/// One token's terms, verified for case, uncapped and unordered: under
/// case-sensitive search a term is kept with its matching case forms, when
/// it has any. A wildcard token matches by its wildcard only, never also
/// typo-tolerantly; typo tolerance is never case-sensitive. Suffix and
/// infix compare the form's characters binary (`substr`, `instr`), so the
/// form needs no escaping.
fn expand_token(
    conn: &Connection,
    vocab: &Vocabulary,
    token: &QueryToken,
    switches: Switches,
    wildcard: Option<Wildcard>,
    fuzzy: bool,
    deadline: Option<Instant>,
) -> Result<Vec<Term>, Stop> {
    let source = Source::of(switches.form);
    let column = source.column;
    let form = match switches.form {
        Form::Normalized => token.normalized.as_str(),
        Form::Diplomatic => token.diplomatic.as_str(),
    };
    let sensitive = switches.case == Case::Sensitive;
    let kind_of = |term: &str, other: MatchKind| {
        if term == form {
            MatchKind::Exact
        } else {
            other
        }
    };

    let (found, other) = match wildcard {
        Some(Wildcard::Suffix) => {
            let found = vocab_terms(
                conn,
                source,
                &format!("substr({column}, -?2) = ?1"),
                (form, form.chars().count() as i64),
                sensitive,
                deadline,
            )?;
            (found, MatchKind::Suffix)
        }
        Some(Wildcard::Infix) => {
            let found = vocab_terms(conn, source, &format!("instr({column}, ?1) > 0"), [form], sensitive, deadline)?;
            (found, MatchKind::Infix)
        }
        Some(Wildcard::Prefix) => {
            let found = match prefix_upper_bound(form) {
                Some(upper) => vocab_terms(
                    conn,
                    source,
                    &format!("{column} >= ?1 AND {column} < ?2"),
                    (form, upper.as_str()),
                    sensitive,
                    deadline,
                )?,
                None => vocab_terms(conn, source, &format!("{column} >= ?1"), [form], sensitive, deadline)?,
            };
            (found, MatchKind::Prefix)
        }
        None if fuzzy && form.chars().count() >= TYPO_MIN_CHARS => {
            let builder = if form.chars().count() <= TYPO_SHORT_MAX_CHARS {
                &*SHORT_TYPOS
            } else {
                &*LONG_TYPOS
            };
            let mut stream = vocab.terms.search(builder.build_dfa(form)).into_stream();
            let mut clock = Clock::new(deadline);
            let mut hits = Vec::new();
            while let Some(bytes) = stream.next() {
                clock.tick()?;
                // The set holds the build's `String` terms.
                if let Ok(s) = std::str::from_utf8(bytes) {
                    hits.push(s.to_owned());
                }
            }
            let hits = serde_json::to_string(&hits).expect("strings serialize");
            let found = vocab_terms(
                conn,
                source,
                &format!("{column} IN (SELECT value FROM json_each(?1))"),
                [hits],
                false,
                deadline,
            )?;
            (found, MatchKind::Approximate)
        }
        None => {
            let found = vocab_terms(conn, source, &format!("{column} = ?1"), [form], sensitive, deadline)?;
            (found, MatchKind::Exact)
        }
    };

    Ok(found
        .into_iter()
        .filter_map(|(term, rows)| {
            let case_forms = rows.case_forms_for(sensitive, token, switches.form, wildcard)?;
            Some(Term {
                kind: kind_of(&term, other),
                term,
                freq: rows.freq,
                case_forms,
            })
        })
        .collect())
}

/// The vocabulary rows of one term.
struct TermRows {
    /// Every case form of the term under case-sensitive search; empty
    /// otherwise.
    case_forms: Vec<String>,
    freq: i64,
}

impl TermRows {
    /// The term's [`Term::case_forms`]: empty when not `sensitive`;
    /// otherwise the case forms matching the token's case-preserved form
    /// (equal; for a prefix, suffix or infix token starting with, ending
    /// with or containing it), `None` when none does.
    /// Diplomatic compares NFC source text; normalized compares the
    /// vocabulary's case-kept normalized form as it is.
    fn case_forms_for(
        &self,
        sensitive: bool,
        token: &QueryToken,
        form: Form,
        wildcard: Option<Wildcard>,
    ) -> Option<Vec<String>> {
        if !sensitive {
            return Some(Vec::new());
        }
        let wanted = match form {
            Form::Diplomatic => &token.source,
            Form::Normalized => &token.normalized_case_kept,
        };
        let matching: Vec<String> = self
            .case_forms
            .iter()
            .filter(|cf| {
                let have: String = match form {
                    Form::Diplomatic => cf.nfc().collect(),
                    Form::Normalized => cf.to_string(),
                };
                match wildcard {
                    Some(Wildcard::Prefix) => have.starts_with(wanted.as_str()),
                    Some(Wildcard::Suffix) => have.ends_with(wanted.as_str()),
                    Some(Wildcard::Infix) => have.contains(wanted.as_str()),
                    None => have == *wanted,
                }
            })
            .cloned()
            .collect();
        (!matching.is_empty()).then_some(matching)
    }
}

/// The vocabulary of a form: its table and the columns of its terms and
/// their case forms.
#[derive(Clone, Copy)]
struct Source {
    table: &'static str,
    column: &'static str,
    case_column: &'static str,
}

impl Source {
    fn of(form: Form) -> Self {
        Self {
            table: match form {
                Form::Normalized => "search_norm_vocab",
                Form::Diplomatic => "search_vocab",
            },
            column: form.column(),
            case_column: match form {
                Form::Normalized => "norm_case",
                Form::Diplomatic => "case_form",
            },
        }
    }
}

/// The terms of `source.column` whose vocabulary rows meet `condition`
/// (over `params`), each with `freq` summed over those rows and, when
/// `sensitive`, every case form of them.
fn vocab_terms(
    conn: &Connection,
    source: Source,
    condition: &str,
    params: impl rusqlite::Params,
    sensitive: bool,
    deadline: Option<Instant>,
) -> Result<Vec<(String, TermRows)>, Stop> {
    let Source { table, column, case_column } = source;
    let case_forms = if sensitive {
        format!("json_group_array({case_column})")
    } else {
        "NULL".to_owned()
    };
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {column}, SUM(freq), {case_forms} FROM {table} \
         WHERE {condition} GROUP BY {column}"
    ))?;
    let mut rows = stmt.query(params)?;
    let mut clock = Clock::new(deadline);
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        clock.tick()?;
        let case_forms = match r.get::<_, Option<String>>(2)? {
            Some(json) => serde_json::from_str(&json).expect("json_group_array yields strings"),
            None => Vec::new(),
        };
        out.push((r.get(0)?, TermRows { case_forms, freq: r.get(1)? }));
    }
    Ok(out)
}

/// The least string above every string that starts with `prefix`, in
/// UTF-8 byte order (SQLite's `BINARY` collation, which is code point
/// order): the prefix with its last character incremented, dropping
/// trailing `char::MAX`. `None` when there is no such string.
pub(crate) fn prefix_upper_bound(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(c) = chars.pop() {
        let next = match c {
            char::MAX => continue,
            '\u{D7FF}' => '\u{E000}',
            c => char::from_u32(c as u32 + 1)?,
        };
        chars.push(next);
        return Some(chars.into_iter().collect());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upper_bound_increments_the_last_character() {
        assert_eq!(prefix_upper_bound("ab").as_deref(), Some("ac"));
        assert_eq!(prefix_upper_bound("fü").as_deref(), Some("fý"));
        assert_eq!(prefix_upper_bound("a\u{D7FF}").as_deref(), Some("a\u{E000}"));
        assert_eq!(prefix_upper_bound("a\u{10FFFF}").as_deref(), Some("b"));
        assert_eq!(prefix_upper_bound("\u{10FFFF}"), None);
        assert_eq!(prefix_upper_bound(""), None);
    }

    #[test]
    fn upper_bound_is_above_every_extension_in_byte_order() {
        for prefix in ["ab", "fü", "ſe", "a\u{10FFFF}"] {
            let upper = prefix_upper_bound(prefix).expect("bound");
            for ext in ["", "a", "\u{7F}", "ü", "\u{FFFF}", "\u{10FFFF}", "\u{10FFFF}z"] {
                let s = format!("{prefix}{ext}");
                assert!(s.as_bytes() < upper.as_bytes(), "{s:?} < {upper:?}");
                assert!(s.as_str() >= prefix);
            }
        }
    }

    #[test]
    fn a_word_without_tokens_has_no_terms() {
        let conn = Connection::open_in_memory().expect("open");
        let vocab = Vocabulary { terms: fst::Set::from_iter(Vec::<&str>::new()).expect("set") };
        let word = QueryWord { tokens: Vec::new(), phrase: false, lead: false, trail: true };
        let switches = Switches { form: Form::Normalized, case: Case::Sensitive, fuzzy: true };
        let terms = expand_word(&conn, &vocab, &word, switches, None)
            .expect("expand")
            .expect("no deadline");
        assert!(terms.tokens.is_empty());
        assert_eq!((terms.matched, terms.used), (0, 0));
    }

    #[test]
    fn vocabulary_is_send_and_sync() {
        fn shared<T: Send + Sync>() {}
        shared::<Vocabulary>();
        shared::<LevenshteinAutomatonBuilder>();
    }
}
