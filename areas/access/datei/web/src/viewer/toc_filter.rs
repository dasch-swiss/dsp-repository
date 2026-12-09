//! The panel's fast filter: a typed term (`toc-q`) that narrows the
//! entries of the panel, a TOC or a table. Term and entry text are folded
//! as the search folds a query ([`TextFolder`]); an entry is kept when every
//! word of the term prefixes a token of its text; a group stays while it,
//! or an entry it holds, is kept.

use super::carried_query::GroupStates;
use crate::ir::search_strings::TextFolder;

/// A term that narrows the panel, with the folder that folds each entry's
/// text as it folded the term.
pub struct TocFilter {
    folder: TextFolder,
    words: Vec<String>,
}

impl TocFilter {
    /// The filter `term` sets; `None` when it folds to no words, which
    /// narrows nothing.
    pub fn new(folder: TextFolder, term: &str) -> Option<Self> {
        let words = folder.fold(term);
        (!words.is_empty()).then_some(TocFilter { folder, words })
    }

    /// Whether an entry reading `text` matches: every word of the term
    /// prefixes one of its tokens.
    pub fn keeps(&self, text: &str) -> bool {
        let tokens = self.folder.fold(text);
        self.words.iter().all(|w| tokens.iter().any(|t| t.starts_with(w.as_str())))
    }
}

/// How the filter leaves one entry of an outline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Narrowed {
    /// Neither it, an entry it holds, nor a group holding it matches.
    Hidden,
    /// Shown as without a filter: no filter is set, or a group holding it
    /// matches, which shows all its entries.
    Shown,
    /// Its own text matches; it holds no match.
    Match,
    /// It holds a match.
    HoldsMatch,
}

impl Narrowed {
    pub fn shown(self) -> bool {
        self != Narrowed::Hidden
    }

    /// Whether a group so narrowed shows its entries: one holding a match
    /// always; one that matches itself unless the reader closed it; any
    /// other as without a filter ([`GroupStates::shown_open`]).
    pub fn open(self, groups: &GroupStates, key: &str, holds_current: bool) -> bool {
        match self {
            Narrowed::HoldsMatch => true,
            Narrowed::Match => groups.shown_open(key, true),
            Narrowed::Shown | Narrowed::Hidden => groups.shown_open(key, holds_current),
        }
    }
}

/// Each entry of an outline narrowed, given each entry's closest enclosing
/// entry (`parent`, which precedes it) and whether its own text matches.
pub fn narrow_outline(parent: &[Option<usize>], matches: &[bool]) -> Vec<Narrowed> {
    let len = parent.len();
    let mut holds = vec![false; len];
    for i in (0..len).rev() {
        if let Some(p) = parent[i] {
            holds[p] |= holds[i] || matches[i];
        }
    }
    let mut under_match = vec![false; len];
    for i in 0..len {
        if let Some(p) = parent[i] {
            under_match[i] = under_match[p] || matches[p];
        }
    }
    (0..len)
        .map(|i| {
            if holds[i] {
                Narrowed::HoldsMatch
            } else if matches[i] {
                Narrowed::Match
            } else if under_match[i] {
                Narrowed::Shown
            } else {
                Narrowed::Hidden
            }
        })
        .collect()
}

/// Each entry's closest enclosing entry: the closest earlier one of a
/// lower level.
pub fn outline_parents(levels: impl IntoIterator<Item = i64>) -> Vec<Option<usize>> {
    let levels: Vec<i64> = levels.into_iter().collect();
    let mut parent = Vec::with_capacity(levels.len());
    let mut ancestors: Vec<usize> = Vec::new();
    for (i, &level) in levels.iter().enumerate() {
        while ancestors.last().is_some_and(|&top| levels[top] >= level) {
            ancestors.pop();
        }
        parent.push(ancestors.last().copied());
        ancestors.push(i);
    }
    parent
}

/// The text a reader sees of an HTML fragment: its tags dropped, its
/// character references decoded.
pub fn html_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(c) = rest.chars().next() {
        match c {
            '<' => match rest.find('>') {
                Some(end) => {
                    // A tag separates words the way the cells it joins do.
                    out.push(' ');
                    rest = &rest[end + 1..];
                }
                None => break,
            },
            '&' => {
                let decoded = rest
                    .find(';')
                    .filter(|&end| end <= 10)
                    .and_then(|end| decode_reference(&rest[1..end]).map(|c| (c, end)));
                match decoded {
                    Some((c, end)) => {
                        out.push(c);
                        rest = &rest[end + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = &rest[1..];
                    }
                }
            }
            c => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

/// The character a reference's name (between `&` and `;`) stands for.
fn decode_reference(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::search_profile::SearchProfile;

    fn filter(term: &str) -> Option<TocFilter> {
        TocFilter::new(TextFolder::new(&SearchProfile::default_profile()), term)
    }

    #[test]
    fn each_word_must_prefix_a_token() {
        let f = filter("mei").unwrap();
        assert!(f.keeps("Hans Meier"));
        assert!(!filter("eier").unwrap().keeps("Hans Meier"));
        assert!(filter("ha mei").unwrap().keeps("Meier, Hans"));
        assert!(!filter("ha mü").unwrap().keeps("Meier, Hans"));
    }

    #[test]
    fn case_and_marks_fold() {
        assert!(filter("MULLER").unwrap().keeps("Müller"));
        assert!(filter("zür").unwrap().keeps("ZURICH"));
    }

    #[test]
    fn a_term_of_no_words_sets_no_filter() {
        assert!(filter("").is_none());
        assert!(filter(" ,; ").is_none());
    }

    #[test]
    fn the_text_of_html_drops_tags_and_decodes_references() {
        assert_eq!(
            html_text("<a href=\"x?a=1&amp;b=2\">Tom &amp; Jerry</a>&#xE9;&#233;&lt;"),
            " Tom & Jerry \u{e9}\u{e9}<"
        );
        assert_eq!(html_text("a & b"), "a & b");
    }

    #[test]
    fn a_group_holding_a_match_or_matching_stays_and_the_rest_goes() {
        // 0 Books
        //   1 Genesis
        //     2 Chapter 1
        //   3 Exodus
        // 4 Notes
        //   5 Note A
        let parent = outline_parents([0, 1, 2, 1, 0, 1]);
        assert_eq!(parent, [None, Some(0), Some(1), Some(0), None, Some(4)]);
        let matches = [false, false, true, false, true, false];
        assert_eq!(
            narrow_outline(&parent, &matches),
            [
                Narrowed::HoldsMatch,
                Narrowed::HoldsMatch,
                Narrowed::Match,
                Narrowed::Hidden,
                Narrowed::Match,
                Narrowed::Shown,
            ]
        );
    }

    #[test]
    fn a_group_holding_a_match_opens_though_closed_and_a_matching_one_unless_closed() {
        let none = GroupStates::default();
        assert!(Narrowed::Match.open(&none, "1", false));
        assert!(!Narrowed::Shown.open(&none, "1", false));
        let closed = GroupStates::from_query_map(&[("toc-closed".to_string(), "1".to_string())].into());
        assert!(Narrowed::HoldsMatch.open(&closed, "1", false));
        assert!(!Narrowed::Match.open(&closed, "1", false));
    }
}
