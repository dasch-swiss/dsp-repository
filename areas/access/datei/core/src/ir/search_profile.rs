//! The per-project search profile: tokenization rules as data.
//!
//! A profile says how element boundaries and omissions shape search
//! tokens. It is a TOML document (`version = 1`), stored as
//! project configuration in `project_meta.search_profile_toml`; an absent
//! row means the shipped default (`resources/search-profile-default.toml`).

use std::fmt;

use serde::{Deserialize, Serialize};

use super::error::CoreError;

/// The only profile version this build understands.
pub const PROFILE_VERSION: u32 = 1;

const DEFAULT_PROFILE_TOML: &str = include_str!("../../resources/search-profile-default.toml");

/// A whole search profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchProfile {
    pub version: u32,
    #[serde(default)]
    pub chars: Chars,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule: Vec<Rule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub substitution: Vec<Substitution>,
}

/// Character classes; every entry is exactly one non-whitespace character.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chars {
    #[serde(default)]
    pub join_hyphens: Vec<String>,
    #[serde(default)]
    pub extra_word_chars: Vec<String>,
    #[serde(default)]
    pub standalone_chars: Vec<String>,
}

/// One rule: a predicate (element, optional attribute, optional ancestor)
/// and what to do with matching elements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub element: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attr: Option<AttrPredicate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ancestor: Option<String>,
    /// What the element does to the token flow; absent means `join`.
    #[serde(default)]
    pub kind: RuleKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim: Option<Trim>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner_whitespace: Option<InnerWhitespace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualifier: Option<String>,
    /// Child elements the element leaves out of its content.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ChildRole>,
}

/// Attribute predicate: presence of `name`, or `name == equals`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttrPredicate {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    #[default]
    Join,
    Split,
    Omit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trim {
    Before,
    After,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InnerWhitespace {
    Formatting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Omit,
}

/// The role one child element plays inside the element of a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChildRole {
    pub element: String,
    pub role: Role,
}

/// A literal replacement applied, in order, to the normalized form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Substitution {
    pub from: String,
    pub to: String,
}

/// The rule of an element among `candidates`, the rules naming its
/// element: of those whose predicates hold, the most specific, ties to the
/// first. `attr` gives the element's attribute values; `open` says whether
/// an ancestor element of that name is open.
pub fn select_rule<'p, 'v>(
    candidates: impl IntoIterator<Item = &'p Rule>,
    attr: impl Fn(&str) -> Option<&'v str>,
    open: impl Fn(&str) -> bool,
) -> Option<&'p Rule> {
    let mut best: Option<&'p Rule> = None;
    for r in candidates {
        if let Some(a) = &r.attr {
            match attr(&a.name) {
                None => continue,
                Some(v) if a.equals.as_deref().is_some_and(|e| e != v) => continue,
                Some(_) => {}
            }
        }
        if r.ancestor.as_deref().is_some_and(|anc| !open(anc)) {
            continue;
        }
        if best.is_none_or(|b| r.specificity() > b.specificity()) {
            best = Some(r);
        }
    }
    best
}

impl Rule {
    /// Predicate specificity; the highest matching level wins.
    /// 4 = element + attr + ancestor, 3 = element + attr,
    /// 2 = element + ancestor, 1 = element.
    pub fn specificity(&self) -> u8 {
        match (self.attr.is_some(), self.ancestor.is_some()) {
            (true, true) => 4,
            (true, false) => 3,
            (false, true) => 2,
            (false, false) => 1,
        }
    }
}

/// One validation error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileProblem {
    UnknownVersion(u32),
    ConflictingRules {
        first: usize,
        second: usize,
        element: String,
    },
    BadCharEntry {
        list: &'static str,
        entry: String,
    },
    /// A tag capital U+E0041–U+E005A, which the search index writes for an
    /// ASCII capital (`search_index::case_term`).
    ReservedCharEntry {
        list: &'static str,
        entry: String,
    },
    BadName {
        what: &'static str,
        name: String,
    },
    EmptySubstitutionSource {
        index: usize,
    },
    /// A token holds no whitespace, so a substitution may not bring any in.
    WhitespaceInSubstitution {
        index: usize,
    },
}

impl fmt::Display for ProfileProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownVersion(v) => {
                write!(f, "unknown profile version {v} (this build reads version {PROFILE_VERSION})")
            }
            Self::ConflictingRules { first, second, element } => write!(
                f,
                "rules #{first} and #{second} on element `{element}` have equal specificity, \
                 are not mutually exclusive and prescribe different behaviour"
            ),
            Self::BadCharEntry { list, entry } => {
                write!(f, "`{list}` entry {entry:?} is not exactly one non-whitespace character")
            }
            Self::ReservedCharEntry { list, entry } => {
                write!(f, "`{list}` entry {entry:?} is reserved by the search index")
            }
            Self::BadName { what, name } => write!(f, "invalid {what} name {name:?}"),
            Self::EmptySubstitutionSource { index } => {
                write!(f, "substitution #{index} has an empty `from`")
            }
            Self::WhitespaceInSubstitution { index } => {
                write!(f, "substitution #{index} contains whitespace")
            }
        }
    }
}

/// A non-fatal finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileWarning {
    /// Substitution `later` interacts with the output or input of the
    /// earlier substitution `earlier`, so the result depends on order.
    OrderDependentSubstitution { earlier: usize, later: usize },
}

impl fmt::Display for ProfileWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OrderDependentSubstitution { earlier, later } => write!(
                f,
                "substitutions #{earlier} and #{later} overlap; the result depends on their order"
            ),
        }
    }
}

/// A profile that passed validation, with its warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validated {
    pub profile: SearchProfile,
    pub warnings: Vec<ProfileWarning>,
}

pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
}

fn mutually_exclusive(a: &Rule, b: &Rule) -> bool {
    match (&a.attr, &b.attr) {
        (Some(x), Some(y)) => x.name == y.name && matches!((&x.equals, &y.equals), (Some(p), Some(q)) if p != q),
        _ => false,
    }
}

/// Whether two rules prescribe the same behaviour. Destructures `Rule`
/// without `..` so a new field must be classified as predicate or behaviour.
fn same_behaviour(a: &Rule, b: &Rule) -> bool {
    let Rule {
        element: _,
        attr: _,
        ancestor: _,
        kind,
        trim,
        inner_whitespace,
        qualifier,
        children,
    } = a;
    let Rule {
        element: _,
        attr: _,
        ancestor: _,
        kind: kind_b,
        trim: trim_b,
        inner_whitespace: inner_whitespace_b,
        qualifier: qualifier_b,
        children: children_b,
    } = b;
    kind == kind_b
        && trim == trim_b
        && inner_whitespace == inner_whitespace_b
        && qualifier == qualifier_b
        && children == children_b
}

impl SearchProfile {
    /// The shipped default profile.
    pub fn default_profile() -> SearchProfile {
        toml::from_str(DEFAULT_PROFILE_TOML).expect("embedded resources/search-profile-default.toml must parse")
    }

    /// Parse and validate a profile document.
    pub fn from_toml(text: &str) -> Result<Validated, CoreError> {
        let profile: SearchProfile = toml::from_str(text)?;
        let warnings = profile.validate()?;
        Ok(Validated { profile, warnings })
    }

    pub fn to_toml(&self) -> Result<String, CoreError> {
        Ok(toml::to_string(self)?)
    }

    /// Check every validation rule; all errors are collected.
    pub fn validate(&self) -> Result<Vec<ProfileWarning>, CoreError> {
        let mut problems = Vec::new();
        if self.version != PROFILE_VERSION {
            problems.push(ProfileProblem::UnknownVersion(self.version));
        }
        self.check_chars(&mut problems);
        self.check_names(&mut problems);
        self.check_rules(&mut problems);
        for (i, s) in self.substitution.iter().enumerate() {
            if s.from.is_empty() {
                problems.push(ProfileProblem::EmptySubstitutionSource { index: i + 1 });
            }
            if s.from.contains(char::is_whitespace) || s.to.contains(char::is_whitespace) {
                problems.push(ProfileProblem::WhitespaceInSubstitution { index: i + 1 });
            }
        }
        if !problems.is_empty() {
            return Err(CoreError::SearchProfileInvalid(problems));
        }
        Ok(self.substitution_warnings())
    }

    fn check_chars(&self, problems: &mut Vec<ProfileProblem>) {
        for (list, entries) in [
            ("join_hyphens", &self.chars.join_hyphens),
            ("extra_word_chars", &self.chars.extra_word_chars),
            ("standalone_chars", &self.chars.standalone_chars),
        ] {
            for e in entries
                .iter()
                .filter(|e| e.chars().count() != 1 || e.chars().all(char::is_whitespace))
            {
                problems.push(ProfileProblem::BadCharEntry { list, entry: e.clone() });
            }
        }
        // The lists a character's class is taken from before its general
        // category; the tag capitals are format characters otherwise.
        for (list, entries) in [
            ("extra_word_chars", &self.chars.extra_word_chars),
            ("standalone_chars", &self.chars.standalone_chars),
        ] {
            for e in entries.iter().filter(|e| e.chars().any(super::search_index::is_tag_capital)) {
                problems.push(ProfileProblem::ReservedCharEntry { list, entry: e.clone() });
            }
        }
    }

    fn check_names(&self, problems: &mut Vec<ProfileProblem>) {
        let mut check = |what: &'static str, name: &str| {
            if !valid_name(name) {
                problems.push(ProfileProblem::BadName { what, name: name.to_string() });
            }
        };
        for r in &self.rule {
            check("element", &r.element);
            if let Some(a) = &r.ancestor {
                check("ancestor", a);
            }
            if let Some(a) = &r.attr {
                check("attribute", &a.name);
            }
            if let Some(q) = &r.qualifier {
                check("qualifier attribute", q);
            }
            for c in &r.children {
                check("child element", &c.element);
            }
        }
    }

    /// Rule numbers in problems are 1-based.
    fn check_rules(&self, problems: &mut Vec<ProfileProblem>) {
        for (i, r) in self.rule.iter().enumerate() {
            for (j, other) in self.rule.iter().enumerate().skip(i + 1) {
                if r.element == other.element
                    && r.specificity() == other.specificity()
                    && !mutually_exclusive(r, other)
                    && !same_behaviour(r, other)
                {
                    problems.push(ProfileProblem::ConflictingRules {
                        first: i + 1,
                        second: j + 1,
                        element: r.element.clone(),
                    });
                }
            }
        }
    }

    fn substitution_warnings(&self) -> Vec<ProfileWarning> {
        let mut warnings = Vec::new();
        for (later, s) in self.substitution.iter().enumerate() {
            for (earlier, e) in self.substitution.iter().enumerate().take(later) {
                if s.to.contains(&e.from) || e.to.contains(&s.from) {
                    warnings
                        .push(ProfileWarning::OrderDependentSubstitution { earlier: earlier + 1, later: later + 1 });
                }
            }
        }
        warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specificity_levels() {
        let mut r = Rule {
            element: "lb".into(),
            attr: None,
            ancestor: None,
            kind: RuleKind::Join,
            trim: None,
            inner_whitespace: None,
            qualifier: None,
            children: vec![],
        };
        assert_eq!(r.specificity(), 1);
        r.ancestor = Some("w".into());
        assert_eq!(r.specificity(), 2);
        r.attr = Some(AttrPredicate { name: "break".into(), equals: None });
        assert_eq!(r.specificity(), 4);
        r.ancestor = None;
        assert_eq!(r.specificity(), 3);
    }

    fn parse(rules: &str) -> Result<Validated, CoreError> {
        SearchProfile::from_toml(&format!("version = 1\n{rules}"))
    }

    #[test]
    fn test_rule_without_kind_joins() {
        let v = parse("[[rule]]\nelement = \"choice\"\ninner_whitespace = \"formatting\"\n").unwrap();
        assert_eq!(v.profile.rule[0].kind, RuleKind::Join);
    }

    #[test]
    fn test_removed_kind_is_refused_naming_it() {
        for kind in ["variants", "optional"] {
            let e = SearchProfile::from_toml(&format!("version = 1\n[[rule]]\nelement = \"x\"\nkind = \"{kind}\"\n"))
                .unwrap_err();
            assert!(e.to_string().contains(kind), "{e}");
        }
    }

    #[test]
    fn test_removed_key_is_refused_naming_it() {
        let e = SearchProfile::from_toml(
            "version = 1\n[[rule]]\nelement = \"w\"\nkind = \"join\"\nnormalized_from = \"norm\"\n",
        )
        .unwrap_err();
        assert!(e.to_string().contains("normalized_from"), "{e}");
    }

    #[test]
    fn test_removed_child_role_is_refused_naming_it() {
        let e = SearchProfile::from_toml(
            "version = 1\n[[rule]]\nelement = \"x\"\nchildren = [{ element = \"y\", role = \"reading\" }]\n",
        )
        .unwrap_err();
        assert!(e.to_string().contains("reading"), "{e}");
    }

    #[test]
    fn test_children_are_legal_on_any_kind() {
        parse("[[rule]]\nelement = \"x\"\nkind = \"split\"\nchildren = [{ element = \"y\", role = \"omit\" }]\n")
            .unwrap();
    }
}
