//! The comparison forms of a token.

use caseless::default_case_fold_str;
use unicode_general_category::{get_general_category, GeneralCategory};
use unicode_normalization::UnicodeNormalization;

use crate::ir::search_profile::Substitution;

/// NFC, per-char lowercase, NFC. ſ, ligatures and ς stay; ß and ẞ agree.
/// Lowercases char by char; `str::to_lowercase` would apply the final-sigma rule.
pub fn diplomatic(s: &str) -> String {
    let nfc: String = s.nfc().collect();
    let lower: String = nfc.chars().flat_map(char::to_lowercase).collect();
    lower.nfc().collect()
}

/// The profile's substitutions in two spellings: `from` and `to` folded like
/// a normalized form, so `from = "ſ"` matches after folding made it `s`; and
/// `from` and `to` as given (marks removed), for the case-kept form.
#[derive(Debug, Default)]
pub struct Substitutions {
    folded: Vec<(String, String)>,
    kept: Vec<(String, String)>,
}

impl Substitutions {
    pub fn new(substitutions: &[Substitution]) -> Self {
        // A `from` of only combining marks becomes "", and
        // `replace("", …)` would insert `to` between every char.
        let pairs = |conv: fn(&str) -> String| {
            substitutions
                .iter()
                .map(|s| (conv(&s.from), conv(&s.to)))
                .filter(|(from, _)| !from.is_empty())
                .collect()
        };
        Self { folded: pairs(fold_strip), kept: pairs(strip_marks) }
    }
}

/// Full case folding, NFD, combining marks removed, NFC, then the
/// substitutions in order.
pub fn normalized(s: &str, substitutions: &Substitutions) -> String {
    let mut out = fold_strip(s);
    for (from, to) in &substitutions.folded {
        out = out.replace(from, to);
    }
    out
}

/// NFD, combining marks removed, NFC, then the substitutions in order, with
/// `from` and `to` matched as given. Case is kept.
pub fn normalized_case_kept(s: &str, substitutions: &Substitutions) -> String {
    let mut out = strip_marks(s);
    for (from, to) in &substitutions.kept {
        out = out.replace(from, to);
    }
    out
}

fn fold_strip(s: &str) -> String {
    strip_marks(&default_case_fold_str(s))
}

fn strip_marks(s: &str) -> String {
    s.nfd()
        .filter(|c| {
            !matches!(
                get_general_category(*c),
                GeneralCategory::NonspacingMark | GeneralCategory::SpacingMark | GeneralCategory::EnclosingMark
            )
        })
        .nfc()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subs(pairs: &[(&str, &str)]) -> Substitutions {
        Substitutions::new(
            &pairs
                .iter()
                .map(|(from, to)| Substitution { from: from.to_string(), to: to.to_string() })
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn diplomatic_keeps_historic_letters() {
        assert_eq!(diplomatic("ſ"), "ſ");
        assert_eq!(diplomatic("ﬁ"), "ﬁ");
        assert_eq!(diplomatic("ς"), "ς");
        assert_eq!(diplomatic("ß"), diplomatic("ẞ"));
        assert_eq!(diplomatic("ΟΔΥΣΣΕΥΣ"), "οδυσσευσ");
    }

    #[test]
    fn normalized_folds_and_strips() {
        let n = |s| normalized(s, &Substitutions::default());
        assert_eq!(n("Straße"), n("STRASSE"));
        assert_eq!(n("STRASSE"), n("strasse"));
        assert_eq!(n("ſ"), "s");
        assert_eq!(n("prinçipio"), "principio");
    }

    #[test]
    fn case_kept_strips_marks_and_keeps_case() {
        let n = |s| normalized_case_kept(s, &Substitutions::default());
        assert_eq!(n("Äpfel"), "Apfel");
        assert_eq!(n("Straße"), "Straße");
        assert_ne!(n("A"), n("a"));
    }

    #[test]
    fn case_kept_substitution_matches_as_given() {
        let s = subs(&[("ſ", "s")]);
        assert_eq!(normalized_case_kept("Weiſs", &s), "Weiss");
        assert_eq!(normalized_case_kept("Weis", &subs(&[("S", "z")])), "Weis");
    }

    #[test]
    fn substitution_sees_folded_forms() {
        assert_eq!(normalized("Sein", &subs(&[("ſ", "z")])), "zein");
    }

    #[test]
    fn substitution_from_only_combining_marks_is_dropped() {
        assert_eq!(normalized("abc", &subs(&[("\u{301}", "x")])), "abc");
    }
}
