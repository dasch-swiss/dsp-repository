//! Search profile: TOML round-trip, embedded default, validation, storage.

use datei_store_build::ir::db::IrDb;
use datei_store_build::ir::error::CoreError;
use datei_store_build::ir::search_profile::*;
use datei_store_build::ir::writes::*;
use tempfile::NamedTempFile;

const FULL: &str = r#"
version = 1

[chars]
join_hyphens = ["-"]
extra_word_chars = ["'"]
standalone_chars = ["⁊"]

[[rule]]
element = "lb"
attr = { name = "break", equals = "no" }
ancestor = "w"
kind = "join"
trim = "both"

[[rule]]
element = "hi"
attr = { name = "rend" }
kind = "join"
qualifier = "rend"

[[rule]]
element = "choice"
kind = "variants"
inner_whitespace = "formatting"
children = [{ element = "am", role = "omit" }, { element = "ex", role = "reading" }]

[[substitution]]
from = "ſ"
to = "s"
"#;

fn problems(text: &str) -> Vec<ProfileProblem> {
    match SearchProfile::from_toml(text) {
        Err(CoreError::SearchProfileInvalid(p)) => p,
        other => panic!("expected SearchProfileInvalid, got {other:?}"),
    }
}

#[test]
fn toml_round_trip_every_field() {
    let v = SearchProfile::from_toml(FULL).unwrap();
    assert!(v.warnings.is_empty());
    let out = v.profile.to_toml().unwrap();
    let again = SearchProfile::from_toml(&out).unwrap().profile;
    assert_eq!(v.profile, again);
    assert_eq!(v.profile.rule[2].children.len(), 2);
    assert_eq!(v.profile.rule[1].attr.as_ref().unwrap().equals, None);
}

#[test]
fn normalized_from_round_trips_through_toml() {
    let v = SearchProfile::from_toml(
        "version = 1\n[[rule]]\nelement = \"w\"\nkind = \"split\"\nnormalized_from = \"norm\"\n",
    )
    .unwrap();
    let out = v.profile.to_toml().unwrap();
    assert!(out.contains("normalized_from = \"norm\""));
    let again = SearchProfile::from_toml(&out).unwrap().profile;
    assert_eq!(v.profile, again);
    assert_eq!(again.rule[0].normalized_from.as_deref(), Some("norm"));
}

#[test]
fn embedded_default_is_clean() {
    let d = SearchProfile::default_profile();
    assert_eq!(d.validate().unwrap(), vec![]);
    let text = d.to_toml().unwrap();
    assert_eq!(SearchProfile::from_toml(&text).unwrap().profile, d);
}

#[test]
fn unknown_version_is_an_error() {
    assert_eq!(problems("version = 2\n"), vec![ProfileProblem::UnknownVersion(2)]);
}

#[test]
fn equal_specificity_conflict_names_both_rules() {
    let p = problems(
        "version = 1\n[[rule]]\nelement = \"lb\"\nkind = \"split\"\n\
         [[rule]]\nelement = \"lb\"\nkind = \"join\"\n",
    );
    assert_eq!(
        p,
        vec![ProfileProblem::ConflictingRules { first: 1, second: 2, element: "lb".into() }]
    );
    let msg = CoreError::SearchProfileInvalid(p).to_string();
    assert!(msg.contains("#1") && msg.contains("#2") && msg.contains("lb"));
    assert!(msg.contains("equal specificity, are not mutually exclusive and prescribe different behaviour"));
}

#[test]
fn mutually_exclusive_attr_values_do_not_conflict_but_presence_and_ancestors_do() {
    let ok = "version = 1\n\
        [[rule]]\nelement = \"lb\"\nattr = { name = \"break\", equals = \"no\" }\nkind = \"join\"\n\
        [[rule]]\nelement = \"lb\"\nattr = { name = \"break\", equals = \"yes\" }\nkind = \"split\"\n";
    SearchProfile::from_toml(ok).unwrap();
    let presence = "version = 1\n\
        [[rule]]\nelement = \"lb\"\nattr = { name = \"break\" }\nkind = \"join\"\n\
        [[rule]]\nelement = \"lb\"\nattr = { name = \"break\", equals = \"yes\" }\nkind = \"split\"\n";
    assert_eq!(problems(presence).len(), 1);
    let anc = "version = 1\n\
        [[rule]]\nelement = \"lb\"\nancestor = \"w\"\nkind = \"join\"\n\
        [[rule]]\nelement = \"lb\"\nancestor = \"p\"\nkind = \"split\"\n";
    assert_eq!(problems(anc).len(), 1);
}

#[test]
fn identical_behaviour_rules_may_coexist() {
    let rules = |second: &str| {
        format!(
            "version = 1\n\
             [[rule]]\nelement = \"lb\"\nattr = {{ name = \"break\", equals = \"no\" }}\nkind = \"join\"\n\
             [[rule]]\nelement = \"lb\"\nattr = {{ name = \"rend\", equals = \"nohyphen\" }}\n{second}"
        )
    };
    SearchProfile::from_toml(&rules("kind = \"join\"\n")).unwrap();
    for different in [
        "kind = \"split\"\n",
        "kind = \"join\"\ntrim = \"both\"\n",
        "kind = \"join\"\nqualifier = \"rend\"\n",
    ] {
        assert_eq!(
            problems(&rules(different)),
            vec![ProfileProblem::ConflictingRules { first: 1, second: 2, element: "lb".into() }]
        );
    }
}

#[test]
fn children_on_non_variants_is_an_error() {
    let p = problems(
        "version = 1\n[[rule]]\nelement = \"am\"\nkind = \"omit\"\n\
         children = [{ element = \"x\", role = \"omit\" }]\n",
    );
    assert_eq!(p, vec![ProfileProblem::ChildrenOnNonVariants { rule: 1, element: "am".into() }]);
}

#[test]
fn whitespace_char_entry_is_an_error() {
    let p = problems("version = 1\n[chars]\nstandalone_chars = [\" \"]\n");
    assert!(matches!(&p[0], ProfileProblem::BadCharEntry { list, .. } if *list == "standalone_chars"));
}

#[test]
fn a_tag_capital_is_reserved_as_a_word_or_standalone_character() {
    assert_eq!(
        problems("version = 1\n[chars]\nextra_word_chars = [\"\\U000E0059\"]\nstandalone_chars = [\"\\U000E0041\"]\n"),
        [
            ProfileProblem::ReservedCharEntry { list: "extra_word_chars", entry: "\u{E0059}".into() },
            ProfileProblem::ReservedCharEntry { list: "standalone_chars", entry: "\u{E0041}".into() },
        ]
    );
}

#[test]
fn multi_char_entry_is_an_error() {
    let p = problems("version = 1\n[chars]\nextra_word_chars = [\"ab\"]\n");
    assert!(matches!(&p[0], ProfileProblem::BadCharEntry { list, .. } if *list == "extra_word_chars"));
    assert_eq!(problems("version = 1\n[chars]\njoin_hyphens = [\"\"]\n").len(), 1);
}

#[test]
fn bad_names_are_errors() {
    assert_eq!(problems("version = 1\n[[rule]]\nelement = \"a b\"\nkind = \"omit\"\n").len(), 1);
    SearchProfile::from_toml(
        "version = 1\n[[rule]]\nelement = \"teiHeader\"\nattr = { name = \"xml:id\" }\nkind = \"omit\"\n",
    )
    .unwrap();
}

#[test]
fn empty_substitution_source_is_an_error() {
    assert_eq!(
        problems("version = 1\n[[substitution]]\nfrom = \"\"\nto = \"x\"\n"),
        vec![ProfileProblem::EmptySubstitutionSource { index: 1 }]
    );
}

#[test]
fn a_substitution_with_whitespace_is_an_error() {
    let p = problems(
        "version = 1\n[[substitution]]\nfrom = \"a\"\nto = \"b\"\n\
         [[substitution]]\nfrom = \"et\"\nto = \"e t\"\n\
         [[substitution]]\nfrom = \"\\t\"\nto = \"x\"\n",
    );
    assert_eq!(
        p,
        vec![
            ProfileProblem::WhitespaceInSubstitution { index: 2 },
            ProfileProblem::WhitespaceInSubstitution { index: 3 },
        ]
    );
    assert_eq!(p[0].to_string(), "substitution #2 contains whitespace");
}

#[test]
fn order_dependent_substitution_warns() {
    let v = SearchProfile::from_toml(
        "version = 1\n[[substitution]]\nfrom = \"a\"\nto = \"b\"\n\
         [[substitution]]\nfrom = \"b\"\nto = \"c\"\n",
    )
    .unwrap();
    assert_eq!(
        v.warnings,
        vec![ProfileWarning::OrderDependentSubstitution { earlier: 1, later: 2 }]
    );
}

#[test]
fn unknown_fields_are_rejected() {
    assert!(SearchProfile::from_toml("version = 1\nbogus = 1\n").is_err());
}

#[test]
fn project_meta_default_set_get() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    assert_eq!(db.get_search_profile().unwrap(), SearchProfile::default_profile());
    let custom = SearchProfile::from_toml(FULL).unwrap().profile;
    db.with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), &custom))
        .unwrap();
    assert_eq!(db.get_search_profile().unwrap(), custom);
    let mut bad = custom.clone();
    bad.version = 9;
    assert!(db
        .with_lifecycle_tx(|tx| IrDb::set_search_profile_in_conn(tx.conn(), &bad))
        .is_err());
    assert_eq!(db.get_search_profile().unwrap(), custom);
}

#[test]
fn a_profile_with_two_problems_reports_both() {
    let p = problems(
        "version = 1\n[[rule]]\nelement = \"a b\"\nkind = \"omit\"\n\
         [[substitution]]\nfrom = \"\"\nto = \"x\"\n",
    );
    assert_eq!(p.len(), 2);
    let msg = CoreError::SearchProfileInvalid(p).to_string();
    assert!(msg.contains("invalid element name") && msg.contains("substitution #1"));
}

#[test]
fn unknown_fields_inside_a_rule_and_an_attr_are_rejected() {
    assert!(SearchProfile::from_toml("version = 1\n[[rule]]\nelement = \"lb\"\nkind = \"join\"\nbogus = 1\n").is_err());
    assert!(SearchProfile::from_toml(
        "version = 1\n[[rule]]\nelement = \"lb\"\nattr = { name = \"n\", bogus = \"x\" }\nkind = \"join\"\n"
    )
    .is_err());
}

#[test]
fn variants_rules_coexist_only_with_identical_children() {
    let rules = |children: &str| {
        format!(
            "version = 1\n\
             [[rule]]\nelement = \"choice\"\nattr = {{ name = \"type\", equals = \"a\" }}\nkind = \"variants\"\nchildren = [{{ element = \"am\", role = \"omit\" }}]\n\
             [[rule]]\nelement = \"choice\"\nattr = {{ name = \"rend\" }}\nkind = \"variants\"\nchildren = [{children}]\n"
        )
    };
    SearchProfile::from_toml(&rules("{ element = \"am\", role = \"omit\" }")).unwrap();
    assert_eq!(
        problems(&rules("{ element = \"ex\", role = \"omit\" }")),
        vec![ProfileProblem::ConflictingRules { first: 1, second: 2, element: "choice".into() }]
    );
}
