//! The query parser.
//!
//! A trailing unescaped `*` marks the last token of an unquoted word or of a
//! phrase as a prefix; a leading unescaped `*` marks the first token as a
//! suffix; a one-token word with both is an infix. A marker `*` needs a
//! non-whitespace or escaped character next to it inside its word or
//! phrase; any other `*` is an ordinary character.

use unicode_normalization::UnicodeNormalization;

use super::{
    Case, Form, Notice, ParseOutcome, Query, QueryToken, QueryWord, Switches, MAX_QUERY_CHARS, MAX_QUERY_WORDS,
};
use crate::ir::search_profile::SearchProfile;
use crate::ir::search_strings::{normalized_case_kept, tokenize, CharClass, CharClasses, Flat, Substitutions, Target};
use crate::ir::types::NodeId;

/// A word as typed: its characters with escapes resolved.
struct RawWord {
    text: String,
    quoted: bool,
    lead: bool,
    trail: bool,
}

/// Parses `input` for the project's `profile`. Returns a blocking notice
/// instead of a query when the input is too long, has too many words, has a
/// wildcard token that is too short in the chosen form, or has no token
/// character.
pub fn parse(input: &str, switches: Switches, profile: &SearchProfile) -> ParseOutcome {
    if input.chars().count() > MAX_QUERY_CHARS {
        return ParseOutcome::Blocked(Notice::TooLong);
    }
    let (raw, word_count) = split(input);
    if word_count > MAX_QUERY_WORDS {
        return ParseOutcome::Blocked(Notice::TooManyWords);
    }

    let classes = CharClasses::new(&profile.chars);
    let subs = Substitutions::new(&profile.substitution);
    let words: Vec<QueryWord> = raw.iter().filter_map(|w| query_word(w, &classes, &subs)).collect();
    if words.is_empty() {
        return ParseOutcome::Blocked(Notice::NoTokenCharacter);
    }
    // The form the matcher will compare.
    let measure = |t: &QueryToken| {
        let form = match (switches.form, switches.case) {
            (Form::Normalized, Case::Insensitive) => &t.normalized,
            (Form::Normalized, Case::Sensitive) => &t.normalized_case_kept,
            (Form::Diplomatic, Case::Insensitive) => &t.diplomatic,
            (Form::Diplomatic, Case::Sensitive) => &t.source,
        };
        form.chars().count()
    };
    let too_short = words.iter().find_map(|w| {
        (0..w.tokens.len()).find_map(|i| {
            let kind = w.wildcard_at(i)?;
            (measure(&w.tokens[i]) < kind.min_chars())
                .then_some(Notice::WildcardTooShort { kind, min: kind.min_chars() })
        })
    });
    if let Some(notice) = too_short {
        return ParseOutcome::Blocked(notice);
    }

    let separators = separators(&raw, &classes);
    let notices = if separators.is_empty() {
        Vec::new()
    } else {
        vec![Notice::SeparatorsNotIndexed(separators)]
    };
    ParseOutcome::Query(Query { words, notices })
}

/// Splits the input into words and counts them; words inside a phrase count.
fn split(input: &str) -> (Vec<RawWord>, usize) {
    let mut words = Vec::new();
    let mut count = 0;
    // (character, escaped)
    let mut buf: Vec<(char, bool)> = Vec::new();
    let mut quoted = false;
    let mut in_piece = false;
    let mut chars = input.chars();

    while let Some(c) = chars.next() {
        let (c, escaped) = if c == '\\' {
            (chars.next().unwrap_or('\\'), true)
        } else {
            (c, false)
        };
        if !escaped && c == '"' {
            flush(&mut buf, quoted, &mut words);
            quoted = !quoted;
            in_piece = false;
            continue;
        }
        if !escaped && c.is_whitespace() {
            if !quoted {
                flush(&mut buf, quoted, &mut words);
            }
            in_piece = false;
            if quoted {
                buf.push((c, false));
            }
            continue;
        }
        if quoted {
            if !in_piece {
                count += 1;
                in_piece = true;
            }
        } else if buf.is_empty() {
            count += 1;
        }
        buf.push((c, escaped));
    }
    flush(&mut buf, quoted, &mut words);
    (words, count)
}

/// Ends the word in `buf`, reading its wildcard markers: a trailing and a
/// leading unescaped `*`, for a phrase too, each needing a non-whitespace
/// or escaped neighbour. A `*` alone (as directly after a closing quote) is
/// an ordinary character. A phrase or word with no characters is dropped.
fn flush(buf: &mut Vec<(char, bool)>, quoted: bool, words: &mut Vec<RawWord>) {
    let touching = |c: Option<&(char, bool)>| c.is_some_and(|(c, escaped)| *escaped || !c.is_whitespace());
    let mut lead = false;
    let mut trail = false;
    if buf.len() > 1 && buf.last() == Some(&('*', false)) && touching(buf.get(buf.len() - 2)) {
        buf.pop();
        trail = true;
    }
    if buf.len() > 1 && buf.first() == Some(&('*', false)) && touching(buf.get(1)) {
        buf.remove(0);
        lead = true;
    }
    if !buf.is_empty() {
        words.push(RawWord {
            text: buf.iter().map(|(c, _)| c).collect(),
            quoted,
            lead,
            trail,
        });
    }
    buf.clear();
}

/// Tokenizes one word; `None` when it has no token character.
fn query_word(w: &RawWord, classes: &CharClasses, subs: &Substitutions) -> Option<QueryWord> {
    let input = [Flat::Text {
        node: NodeId(0),
        doc_order: 0,
        text: &w.text,
        char_offset: 0,
        ancestor_set_id: 0,
        target: Target::Both,
    }];
    let tokens: Vec<QueryToken> = tokenize(classes, &input, subs)
        .into_iter()
        .map(|t| {
            let source: String = t.case_form.nfc().collect();
            let mut case_kept = normalized_case_kept(&source, subs);
            // Like the engine's normalized form, a token is never empty.
            if case_kept.is_empty() {
                case_kept.clone_from(&source);
            }
            QueryToken {
                source,
                diplomatic: t.diplomatic,
                normalized: t.normalized,
                normalized_case_kept: case_kept,
            }
        })
        .collect();
    if tokens.is_empty() {
        return None;
    }
    Some(QueryWord {
        phrase: w.quoted || tokens.len() > 1,
        lead: w.lead,
        trail: w.trail,
        tokens,
    })
}

/// The characters of the words that are separators in the profile, once
/// each, in order of first appearance.
fn separators(raw: &[RawWord], classes: &CharClasses) -> Vec<char> {
    let mut out = Vec::new();
    for c in raw.iter().flat_map(|w| w.text.chars()) {
        if !c.is_whitespace() && classes.classify(c) == CharClass::Separator && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}
