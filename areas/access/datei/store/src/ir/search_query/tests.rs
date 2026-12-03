use super::*;
use crate::ir::search_profile::{SearchProfile, Substitution};

const NORM: Switches = Switches {
    form: Form::Normalized,
    case: Case::Insensitive,
    fuzzy: false,
};
const PREFIX_SHORT: Notice = Notice::WildcardTooShort { kind: Wildcard::Prefix, min: MIN_WILDCARD_CHARS };
const DIPL: Switches = Switches { form: Form::Diplomatic, ..NORM };

fn query(input: &str) -> Query {
    query_with(input, &SearchProfile::default_profile())
}

fn query_with(input: &str, profile: &SearchProfile) -> Query {
    match parse(input, NORM, profile) {
        ParseOutcome::Query(q) => q,
        ParseOutcome::Blocked(n) => panic!("blocked: {n:?}"),
    }
}

fn blocked(input: &str, switches: Switches) -> Notice {
    match parse(input, switches, &SearchProfile::default_profile()) {
        ParseOutcome::Blocked(n) => n,
        ParseOutcome::Query(q) => panic!("parsed: {q:?}"),
    }
}

/// Per word: the normalized tokens, phrase flag, lead flag, trail flag.
fn shape(q: &Query) -> Vec<(Vec<&str>, bool, bool, bool)> {
    q.words
        .iter()
        .map(|w| {
            (
                w.tokens.iter().map(|t| t.normalized.as_str()).collect(),
                w.phrase,
                w.lead,
                w.trail,
            )
        })
        .collect()
}

fn with_apostrophe() -> SearchProfile {
    let mut p = SearchProfile::default_profile();
    p.chars.extra_word_chars.push("'".into());
    p
}

fn with_standalone(c: &str) -> SearchProfile {
    let mut p = SearchProfile::default_profile();
    p.chars.standalone_chars.push(c.into());
    p
}

#[test]
fn whitespace_separates_words() {
    let q = query("  ab \t cd ");
    assert_eq!(
        shape(&q),
        [(vec!["ab"], false, false, false), (vec!["cd"], false, false, false)]
    );
}

#[test]
fn escaped_star_is_literal_and_not_a_prefix() {
    let q = query(r"ab\*");
    assert_eq!(shape(&q), [(vec!["ab"], false, false, false)]);
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec!['*'])]);
}

#[test]
fn escaped_quote_does_not_open_a_phrase() {
    let q = query(r#"\"ab cd"#);
    assert_eq!(
        shape(&q),
        [(vec!["ab"], false, false, false), (vec!["cd"], false, false, false)]
    );
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec!['"'])]);
}

#[test]
fn escaped_quote_does_not_close_a_phrase() {
    let q = query(r#""ab\" cd""#);
    assert_eq!(shape(&q), [(vec!["ab", "cd"], true, false, false)]);
}

#[test]
fn escaped_backslash_is_one_literal_backslash() {
    let q = query(r"ab\\cd");
    assert_eq!(shape(&q), [(vec!["ab", "cd"], true, false, false)]);
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec!['\\'])]);
}

#[test]
fn backslash_before_an_ordinary_character_yields_that_character() {
    assert_eq!(shape(&query(r"\abc")), [(vec!["abc"], false, false, false)]);
}

#[test]
fn escaped_space_belongs_to_the_word() {
    assert_eq!(shape(&query(r"ab\ cd")), [(vec!["ab", "cd"], true, false, false)]);
}

#[test]
fn quotes_make_a_phrase() {
    assert_eq!(
        shape(&query(r#""ab cd" ef"#)),
        [
            (vec!["ab", "cd"], true, false, false),
            (vec!["ef"], false, false, false)
        ]
    );
}

#[test]
fn a_quoted_single_word_is_a_phrase() {
    assert_eq!(shape(&query(r#""ab""#)), [(vec!["ab"], true, false, false)]);
}

#[test]
fn unclosed_quote_closes_at_the_end() {
    assert_eq!(
        shape(&query(r#"ab "cd ef"#)),
        [
            (vec!["ab"], false, false, false),
            (vec!["cd", "ef"], true, false, false)
        ]
    );
    assert_eq!(shape(&query(r#""cd ef"#)), [(vec!["cd", "ef"], true, false, false)]);
}

#[test]
fn empty_phrase_is_ignored() {
    assert_eq!(shape(&query(r#""" ab"#)), [(vec!["ab"], false, false, false)]);
    assert_eq!(blocked(r#""""#, NORM), Notice::NoTokenCharacter);
}

#[test]
fn star_inside_quotes_is_a_separator() {
    let q = query(r#""ab*cd""#);
    assert_eq!(shape(&q), [(vec!["ab", "cd"], true, false, false)]);
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec!['*'])]);
}

#[test]
fn trailing_star_marks_a_prefix() {
    assert_eq!(shape(&query("ab*")), [(vec!["ab"], false, false, true)]);
}

#[test]
fn star_in_the_middle_is_an_ordinary_character() {
    let q = query("ab*cd");
    assert_eq!(shape(&q), [(vec!["ab", "cd"], true, false, false)]);
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec!['*'])]);
}

#[test]
fn prefix_on_a_split_word_applies_to_its_last_token() {
    assert_eq!(shape(&query("ab-cd*")), [(vec!["ab", "cd"], true, false, true)]);
}

#[test]
fn a_bare_star_has_no_token_character() {
    assert_eq!(blocked("*", NORM), Notice::NoTokenCharacter);
}

#[test]
fn length_boundary_is_200_characters() {
    assert!(matches!(
        parse(&"a".repeat(200), NORM, &SearchProfile::default_profile()),
        ParseOutcome::Query(_)
    ));
    assert_eq!(blocked(&"a".repeat(201), NORM), Notice::TooLong);
}

#[test]
fn word_boundary_is_10_words_and_phrase_words_count() {
    let ten = "a b c d e f g h i j";
    assert_eq!(query(ten).words.len(), 10);
    assert_eq!(blocked(&format!("{ten} k"), NORM), Notice::TooManyWords);
    assert_eq!(blocked(&format!("\"{ten} k\""), NORM), Notice::TooManyWords);
}

#[test]
fn prefix_boundary_is_two_characters_after_normalization() {
    assert_eq!(blocked("a*", NORM), PREFIX_SHORT);
    assert_eq!(blocked("\u{e4}*", NORM), PREFIX_SHORT);
    assert!(matches!(
        parse("ab*", NORM, &SearchProfile::default_profile()),
        ParseOutcome::Query(_)
    ));
}

#[test]
fn prefix_length_is_measured_in_the_chosen_form() {
    // normalized `ß` is `ss`: two characters; diplomatic `ß` is one.
    assert!(matches!(
        parse("\u{df}*", NORM, &SearchProfile::default_profile()),
        ParseOutcome::Query(_)
    ));
    assert_eq!(blocked("\u{df}*", DIPL), PREFIX_SHORT);
}

#[test]
fn prefix_length_follows_the_case_switch() {
    let sensitive = Switches { case: Case::Sensitive, ..NORM };
    // normalized case-kept `\u{df}` is one character; folded it is `ss`.
    assert_eq!(blocked("\u{df}*", sensitive), PREFIX_SHORT);
    assert!(matches!(
        parse("\u{df}*", NORM, &SearchProfile::default_profile()),
        ParseOutcome::Query(_)
    ));
    let dipl_sensitive = Switches { case: Case::Sensitive, ..DIPL };
    assert_eq!(blocked("\u{df}*", dipl_sensitive), PREFIX_SHORT);
    assert!(matches!(
        parse("\u{c4}b*", dipl_sensitive, &SearchProfile::default_profile()),
        ParseOutcome::Query(_)
    ));
}

#[test]
fn star_after_a_closing_quote_is_an_ordinary_character() {
    let q = query(r#""ab cd"*"#);
    assert_eq!(shape(&q), [(vec!["ab", "cd"], true, false, false)]);
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec!['*'])]);
}

#[test]
fn stripped_characters_are_not_reported_as_separators() {
    let q = query("ab\u{200b}cd ef\u{ad}gh");
    assert_eq!(
        shape(&q),
        [(vec!["abcd"], false, false, false), (vec!["efgh"], false, false, false)]
    );
    assert!(q.notices.is_empty());
}

#[test]
fn default_profile_splits_an_apostrophe_and_reports_it() {
    let q = query("l'homme");
    assert_eq!(shape(&q), [(vec!["l", "homme"], true, false, false)]);
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec!['\''])]);
}

#[test]
fn separators_are_reported_once_in_order() {
    let q = query("a;b,a;c");
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec![';', ','])]);
}

#[test]
fn syntax_characters_and_whitespace_are_not_reported() {
    assert!(query(r#""ab cd" ef*"#).notices.is_empty());
}

#[test]
fn sharp_s_and_ss_share_the_normalized_form() {
    let n = |s: &str| query(s).words[0].tokens[0].normalized.clone();
    assert_eq!(n("Stra\u{df}e"), n("STRASSE"));
}

#[test]
fn diplomatic_keeps_long_s_apart_and_joins_sharp_s_cases() {
    let d = |s: &str| query(s).words[0].tokens[0].diplomatic.clone();
    assert_ne!(d("\u{17f}"), d("s"));
    assert_eq!(d("\u{df}"), d("\u{1e9e}"));
}

#[test]
fn token_carries_all_four_forms() {
    let mut p = SearchProfile::default_profile();
    p.substitution.push(Substitution { from: "\u{17f}".into(), to: "s".into() });
    let t = &query_with("\u{c4}\u{17f}", &p).words[0].tokens[0];
    assert_eq!(t.source, "\u{c4}\u{17f}");
    assert_eq!(t.diplomatic, "\u{e4}\u{17f}");
    assert_eq!(t.normalized, "as");
    assert_eq!(t.normalized_case_kept, "As");
}

#[test]
fn case_j_apostrophe_word_character() {
    let q = query_with("l'homme et l'esprit", &with_apostrophe());
    assert!(q.notices.is_empty());
    let src: Vec<_> = q.words.iter().map(|w| w.tokens[0].source.as_str()).collect();
    assert_eq!(src, ["l'homme", "et", "l'esprit"]);
    assert_eq!(
        shape(&query("l'homme et l'esprit")),
        [
            (vec!["l", "homme"], true, false, false),
            (vec!["et"], false, false, false),
            (vec!["l", "esprit"], true, false, false)
        ]
    );
}

#[test]
fn case_k_private_use_character_with_substitution() {
    let mut p = SearchProfile::default_profile();
    let q = query_with("der \u{e5dc}ein", &p);
    assert_eq!(q.words[1].tokens[0].source, "\u{e5dc}ein");
    p.substitution.push(Substitution { from: "\u{e5dc}".into(), to: "s".into() });
    assert_eq!(query_with("der \u{e5dc}ein", &p).words[1].tokens[0].normalized, "sein");
}

#[test]
fn case_l_standalone_character() {
    let mut p = with_standalone("\u{204a}");
    assert_eq!(shape(&query_with("\u{204a}", &p)), [(vec!["\u{204a}"], false, false, false)]);
    assert_eq!(blocked("\u{204a}", NORM), Notice::NoTokenCharacter);
    assert_eq!(
        shape(&query_with("Petrus\u{204a}Paulus", &p)),
        [(vec!["petrus", "\u{204a}", "paulus"], true, false, false)]
    );
    assert_eq!(
        shape(&query("Petrus\u{204a}Paulus")),
        [(vec!["petrus", "paulus"], true, false, false)]
    );
    p.substitution.push(Substitution { from: "\u{204a}".into(), to: "et".into() });
    assert_eq!(
        shape(&query_with("Petrus\u{204a}Paulus", &p)),
        [(vec!["petrus", "et", "paulus"], true, false, false)]
    );
}

#[test]
fn case_m_decomposed_input() {
    assert_eq!(query("prin\u{e7}ipio").words, query("princ\u{327}ipio").words);
    let t = &query("princ\u{327}ipio").words[0].tokens[0];
    assert_eq!(t.source, "prin\u{e7}ipio");
    assert_eq!(t.normalized, "principio");
}

#[test]
fn fuzzy_is_effective_only_for_normalized_case_insensitive() {
    let eff = |form, case, fuzzy| Switches { form, case, fuzzy }.fuzzy_effective();
    use Case::*;
    use Form::*;
    assert!(eff(Normalized, Insensitive, true));
    assert!(!eff(Normalized, Sensitive, true));
    assert!(!eff(Diplomatic, Insensitive, true));
    assert!(!eff(Diplomatic, Sensitive, true));
    assert!(!eff(Normalized, Insensitive, false));
}

const SUFFIX_SHORT: Notice = Notice::WildcardTooShort { kind: Wildcard::Suffix, min: MIN_WILDCARD_CHARS };
const INFIX_SHORT: Notice = Notice::WildcardTooShort { kind: Wildcard::Infix, min: MIN_INFIX_CHARS };

#[test]
fn leading_star_marks_a_suffix() {
    assert_eq!(shape(&query("*eller")), [(vec!["eller"], false, true, false)]);
}

#[test]
fn an_escaped_space_is_a_neighbour_of_the_star() {
    assert_eq!(shape(&query("ab\\ *")), [(vec!["ab"], false, false, true)]);
}

#[test]
fn both_stars_mark_an_infix() {
    assert_eq!(shape(&query("*ell*")), [(vec!["ell"], false, true, true)]);
}

#[test]
fn phrase_marks_its_first_and_last_words() {
    assert_eq!(shape(&query("\"*eller brief*\"")), [(vec!["eller", "brief"], true, true, true)]);
}

#[test]
fn one_word_phrase_with_both_stars_is_an_infix() {
    assert_eq!(shape(&query("\"*ell*\"")), [(vec!["ell"], true, true, true)]);
}

#[test]
fn star_inside_a_word_is_not_a_wildcard() {
    let q = query("ke*ler");
    assert_eq!(shape(&q), [(vec!["ke", "ler"], true, false, false)]);
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec!['*'])]);
}

#[test]
fn star_beside_whitespace_in_a_phrase_is_ordinary() {
    let q = query("\"* foo\"");
    assert_eq!(shape(&q), [(vec!["foo"], true, false, false)]);
    assert_eq!(q.notices, [Notice::SeparatorsNotIndexed(vec!['*'])]);
}

#[test]
fn double_star_has_no_token_character() {
    assert_eq!(blocked("**", NORM), Notice::NoTokenCharacter);
}

#[test]
fn suffix_boundary_is_two_characters() {
    assert_eq!(blocked("*a", NORM), SUFFIX_SHORT);
    assert_eq!(shape(&query("*ab")), [(vec!["ab"], false, true, false)]);
}

#[test]
fn infix_boundary_is_three_characters() {
    assert_eq!(blocked("*ab*", NORM), INFIX_SHORT);
    assert_eq!(shape(&query("*abc*")), [(vec!["abc"], false, true, true)]);
}

#[test]
fn boundaries_are_measured_in_the_chosen_form_and_case() {
    let norm_sensitive = Switches { case: Case::Sensitive, ..NORM };
    let dipl_sensitive = Switches { case: Case::Sensitive, ..DIPL };
    let ok = |input: &str, switches| {
        assert!(matches!(
            parse(input, switches, &SearchProfile::default_profile()),
            ParseOutcome::Query(_)
        ));
    };
    // Normalized `ß` is `ss`; diplomatic and case-kept `ß` are one character.
    ok("*\u{df}", NORM);
    assert_eq!(blocked("*\u{df}*", NORM), INFIX_SHORT);
    ok("*\u{df}a*", NORM);
    for switches in [DIPL, norm_sensitive, dipl_sensitive] {
        assert_eq!(blocked("*\u{df}", switches), SUFFIX_SHORT);
        assert_eq!(blocked("*\u{df}a*", switches), INFIX_SHORT);
        ok("*\u{df}a", switches);
        ok("*\u{df}ab*", switches);
    }
}
