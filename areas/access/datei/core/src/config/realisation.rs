//! Realisation configuration: a project's named choices between the forms a
//! text carries (spelling, correction, abbreviation, ...), and where in the
//! encoding each choice is found.
//!
//! Types and syntax checks only; nothing here reads a document.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The level selector that stands for every level of a realisation.
pub const ALL: &str = "all";
/// Reserved level of an optional place: the element is absent.
pub const NONE_LEVEL: &str = "none";
/// Reserved level of an attribute place: the element's own text.
pub const TEXT_LEVEL: &str = "text";

const RESERVED: [&str; 3] = [ALL, TEXT_LEVEL, NONE_LEVEL];

/// Whether `s` is an XML name without a prefix: an ASCII letter or `_`, then
/// ASCII letters, digits, `-`, `_` and `.`.
fn is_local_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Whether `s` is an XML name, optionally prefixed once (`me:norm`).
fn is_xml_name(s: &str) -> bool {
    let mut parts = s.split(':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(local), None, _) => is_local_name(local),
        (Some(prefix), Some(local), None) => is_local_name(prefix) && is_local_name(local),
        _ => false,
    }
}

/// The name of a [`Realisation`]: lowercase letters, digits and `-`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct RealisationName(String);

impl RealisationName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RealisationName {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        if value.is_empty() {
            return Err("a realisation name must not be empty".to_string());
        }
        if !value.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            return Err(format!("realisation name {value:?} may only use a-z, 0-9 and '-'"));
        }
        Ok(Self(value))
    }
}

impl From<RealisationName> for String {
    fn from(name: RealisationName) -> String {
        name.0
    }
}

impl fmt::Display for RealisationName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An XML element or attribute name, optionally prefixed (`prefix:local`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct XmlName(String);

impl XmlName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for XmlName {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        if is_xml_name(&value) {
            Ok(Self(value))
        } else {
            Err(format!("{value:?} is not an XML name"))
        }
    }
}

impl From<XmlName> for String {
    fn from(name: XmlName) -> String {
        name.0
    }
}

/// The name of a level: an element name, an attribute name, or the reserved
/// `none` / `text`. `all` is a selector, never a level.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct LevelName(String);

impl LevelName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A level name from a string already known to be valid: a name of a
    /// validated [`Place`] or one of the reserved levels.
    pub(crate) fn from_valid(name: &str) -> Self {
        debug_assert!(name != ALL && is_xml_name(name), "{name:?}");
        Self(name.to_string())
    }
}

impl TryFrom<String> for LevelName {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        if value == ALL {
            return Err("\"all\" selects every level and cannot name one".to_string());
        }
        if value.is_empty() || !is_xml_name(&value) {
            return Err(format!("{value:?} is not a level name"));
        }
        Ok(Self(value))
    }
}

impl From<LevelName> for String {
    fn from(name: LevelName) -> String {
        name.0
    }
}

impl fmt::Display for LevelName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The `level` of a [`Realisation`]: every level (`"all"`) or one named level.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub enum LevelSelector {
    All,
    Named(LevelName),
}

impl TryFrom<String> for LevelSelector {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        if value == ALL {
            Ok(Self::All)
        } else {
            LevelName::try_from(value).map(Self::Named)
        }
    }
}

impl From<LevelSelector> for String {
    fn from(selector: LevelSelector) -> String {
        match selector {
            LevelSelector::All => ALL.to_string(),
            LevelSelector::Named(name) => name.0,
        }
    }
}

impl fmt::Display for LevelSelector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::All => f.write_str(ALL),
            Self::Named(name) => name.fmt(f),
        }
    }
}

/// How an element carries its forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceKind {
    /// The form is the value of this attribute.
    Value { attribute: XmlName },
    /// The forms are these child elements, two or more.
    Pair { forms: Vec<XmlName> },
    /// The element's content is present or absent.
    Optional,
}

/// One element a [`Realisation`] applies to, and how it carries its forms.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "RawPlace", into = "RawPlace")]
pub struct Place {
    element: XmlName,
    kind: PlaceKind,
}

impl Place {
    pub fn element(&self) -> &XmlName {
        &self.element
    }

    pub fn kind(&self) -> &PlaceKind {
        &self.kind
    }

    /// Every field, so a caller that must account for each destructures the
    /// result and stops compiling when a field is added.
    pub fn parts(&self) -> (&XmlName, &PlaceKind) {
        let Place { element, kind } = self;
        (element, kind)
    }
}

/// The file shape of a [`Place`].
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawPlace {
    element: XmlName,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attribute: Option<XmlName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    forms: Option<Vec<XmlName>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    optional: Option<bool>,
}

impl TryFrom<RawPlace> for Place {
    type Error = String;

    fn try_from(raw: RawPlace) -> Result<Self, String> {
        let element = raw.element;
        let optional = match raw.optional {
            Some(false) => {
                return Err(format!("place {:?}: optional = false is not a kind; omit it", element.as_str()));
            }
            Some(true) => true,
            None => false,
        };
        let reserved = |name: &XmlName, role: &str| -> Result<(), String> {
            if RESERVED.contains(&name.as_str()) {
                Err(format!(
                    "place {:?}: {role} {:?} is a reserved word; reserved words are {}",
                    element.as_str(),
                    name.as_str(),
                    RESERVED.join(", ")
                ))
            } else {
                Ok(())
            }
        };
        if let Some(attribute) = &raw.attribute {
            reserved(attribute, "attribute")?;
        }
        for form in raw.forms.iter().flatten() {
            reserved(form, "form")?;
        }
        if optional {
            reserved(&element, "optional element")?;
        }
        let stated = usize::from(raw.attribute.is_some()) + usize::from(raw.forms.is_some()) + usize::from(optional);
        let kind = match (raw.attribute, raw.forms, optional) {
            (Some(attribute), None, false) => PlaceKind::Value { attribute },
            (None, Some(forms), false) => {
                if forms.len() < 2 {
                    return Err(format!(
                        "place {:?}: forms needs two or more names, found {}",
                        element.as_str(),
                        forms.len()
                    ));
                }
                PlaceKind::Pair { forms }
            }
            (None, None, true) => PlaceKind::Optional,
            _ if stated == 0 => {
                return Err(format!(
                    "place {:?}: needs one of attribute, forms or optional = true",
                    element.as_str()
                ));
            }
            _ => {
                return Err(format!(
                    "place {:?}: exactly one of attribute, forms or optional = true is allowed, found {stated}",
                    element.as_str()
                ));
            }
        };
        Ok(Self { element, kind })
    }
}

impl From<Place> for RawPlace {
    fn from(place: Place) -> RawPlace {
        let mut raw = RawPlace {
            element: place.element,
            attribute: None,
            forms: None,
            optional: None,
        };
        match place.kind {
            PlaceKind::Value { attribute } => raw.attribute = Some(attribute),
            PlaceKind::Pair { forms } => raw.forms = Some(forms),
            PlaceKind::Optional => raw.optional = Some(true),
        }
        raw
    }
}

/// The levels of a realisation that diplomatic search finds; when set, this
/// list replaces the default derived from TEI.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RealisationSearch {
    diplomatic: Vec<LevelName>,
}

impl RealisationSearch {
    pub fn diplomatic(&self) -> &[LevelName] {
        &self.diplomatic
    }
}

/// One named realisation of a project's `[[realisation]]` list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "RawRealisation", into = "RawRealisation")]
pub struct Realisation {
    name: RealisationName,
    places: Vec<Place>,
    level: Option<LevelSelector>,
    search: Option<RealisationSearch>,
}

/// The file shape of a [`Realisation`].
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RawRealisation {
    name: RealisationName,
    places: Vec<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    level: Option<LevelSelector>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    search: Option<RealisationSearch>,
}

impl TryFrom<RawRealisation> for Realisation {
    type Error = String;

    fn try_from(raw: RawRealisation) -> Result<Self, String> {
        if raw.places.is_empty() {
            return Err(format!("realisation {:?} needs at least one place", raw.name.as_str()));
        }
        Ok(Self {
            name: raw.name,
            places: raw.places,
            level: raw.level,
            search: raw.search,
        })
    }
}

impl From<Realisation> for RawRealisation {
    fn from(r: Realisation) -> RawRealisation {
        RawRealisation {
            name: r.name,
            places: r.places,
            level: r.level,
            search: r.search,
        }
    }
}

impl Realisation {
    pub fn name(&self) -> &RealisationName {
        &self.name
    }

    pub fn places(&self) -> &[Place] {
        &self.places
    }

    pub fn level(&self) -> Option<&LevelSelector> {
        self.level.as_ref()
    }

    pub fn search(&self) -> Option<&RealisationSearch> {
        self.search.as_ref()
    }

    /// Every field, so a caller that must account for each destructures the
    /// result and stops compiling when a field is added.
    pub fn parts(&self) -> (&RealisationName, &[Place], Option<&LevelSelector>, Option<&RealisationSearch>) {
        let Realisation { name, places, level, search } = self;
        (name, places, level.as_ref(), search.as_ref())
    }
}

/// What one view sets for one realisation (`view.realisation`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ViewRealisation {
    /// The level the view shows; absent leaves the project's choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<LevelSelector>,
    /// Whether the view shows the nearest level where its own is missing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub substitute: bool,
}

/// A view's settings by realisation name.
pub type ViewRealisations = std::collections::BTreeMap<RealisationName, ViewRealisation>;

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Deserialize, Serialize, PartialEq)]
    struct Doc {
        realisation: Vec<Realisation>,
    }

    const FOUR: &str = r#"
[[realisation]]
name = "spelling"
places = [ { element = "w", attribute = "norm" }, { element = "pc", attribute = "norm" } ]

[[realisation]]
name = "corrections"
places = [ { element = "choice", forms = ["sic", "corr"] } ]
level = "corr"

[[realisation]]
name = "abbreviations"
places = [ { element = "choice", forms = ["abbr", "expan"] } ]
search = { diplomatic = ["abbr", "expan"] }

[[realisation]]
name = "deletions"
places = [ { element = "del", optional = true } ]
"#;

    fn one(name: &str) -> String {
        format!("[[realisation]]\nname = {name:?}\nplaces = [ {{ element = \"w\", attribute = \"norm\" }} ]\n")
    }

    #[test]
    fn test_four_realisations_toml_parses_and_round_trips() {
        let doc: Doc = toml::from_str(FOUR).unwrap();
        assert_eq!(doc.realisation.len(), 4);
        assert_eq!(doc.realisation[0].places().len(), 2);
        assert_eq!(doc.realisation[3].places()[0].kind(), &PlaceKind::Optional);
        assert_eq!(doc.realisation[1].places()[0].element().as_str(), "choice");
        assert_eq!(doc.realisation[2].search().unwrap().diplomatic()[1].as_str(), "expan");
        let back: Doc = toml::from_str(&toml::to_string(&doc).unwrap()).unwrap();
        assert_eq!(back, doc);
    }

    #[test]
    fn test_realisation_name_bad_characters_refused() {
        for bad in ["Spelling", "a_b", "a b", ""] {
            assert!(toml::from_str::<Doc>(&one(bad)).is_err(), "{bad:?} accepted");
        }
        assert!(toml::from_str::<Doc>(&one("my-name-2")).is_ok());
    }

    #[test]
    fn test_bad_place_refused_with_named_problem() {
        let cases = [
            (r#"{ element = "w", attribute = "norm", forms = ["a", "b"] }"#, "exactly one"),
            (r#"{ element = "w" }"#, "needs one of"),
            (r#"{ element = "w", forms = ["a"] }"#, "two or more"),
            (r#"{ element = "w", optional = false }"#, "optional = false"),
            (r#"{ element = "w", attribute = "norm", extra = 1 }"#, "unknown field"),
        ];
        for (place, expected) in cases {
            let text = format!("[[realisation]]\nname = \"x\"\nplaces = [ {place} ]\n");
            let err = toml::from_str::<Doc>(&text).unwrap_err().to_string();
            assert!(err.contains(expected), "{place}: {err}");
        }
    }

    #[test]
    fn test_no_places_refused() {
        let text = "[[realisation]]\nname = \"x\"\nplaces = []\n";
        let err = toml::from_str::<Doc>(text).unwrap_err().to_string();
        assert!(err.contains("at least one place"), "{err}");
    }

    #[test]
    fn test_level_all_parses_as_selector_and_level_name_refuses_all() {
        let text = format!("{}level = \"all\"\n", one("x"));
        let doc: Doc = toml::from_str(&text).unwrap();
        assert_eq!(doc.realisation[0].level(), Some(&LevelSelector::All));
        assert!(LevelName::try_from("all".to_string()).is_err());
        assert!(LevelName::try_from("none".to_string()).is_ok());
        assert!(LevelName::try_from("text".to_string()).is_ok());
        let named = LevelSelector::try_from("corr".to_string()).unwrap();
        assert_eq!(named, LevelSelector::Named(LevelName::try_from("corr".to_string()).unwrap()));
    }

    #[test]
    fn test_non_xml_names_refused() {
        for place in [
            r#"{ element = "a b", attribute = "norm" }"#,
            r#"{ element = "", attribute = "norm" }"#,
            r#"{ element = "w", attribute = "no rm" }"#,
            r#"{ element = "w", forms = ["a", "b<"] }"#,
        ] {
            let text = format!("[[realisation]]\nname = \"x\"\nplaces = [ {place} ]\n");
            assert!(toml::from_str::<Doc>(&text).is_err(), "{place} accepted");
        }
        for bad in ["1abc", "-x", ".", "a:b:c", ":", "a:", ":a", "a b"] {
            assert!(XmlName::try_from(bad.to_string()).is_err(), "{bad:?} accepted");
        }
        for good in ["me:norm", "w", "_x", "a-b.c1"] {
            assert!(XmlName::try_from(good.to_string()).is_ok(), "{good:?} refused");
        }
    }

    #[test]
    fn test_reserved_words_in_places_refused_naming_the_word() {
        let cases = [
            (r#"{ element = "w", attribute = "all" }"#, "all"),
            (r#"{ element = "w", attribute = "text" }"#, "text"),
            (r#"{ element = "w", attribute = "none" }"#, "none"),
            (r#"{ element = "c", forms = ["a", "none"] }"#, "none"),
            (r#"{ element = "c", forms = ["text", "b"] }"#, "text"),
            (r#"{ element = "c", forms = ["all", "b"] }"#, "all"),
            (r#"{ element = "none", optional = true }"#, "none"),
            (r#"{ element = "text", optional = true }"#, "text"),
            (r#"{ element = "all", optional = true }"#, "all"),
        ];
        for (place, word) in cases {
            let text = format!("[[realisation]]\nname = \"x\"\nplaces = [ {place} ]\n");
            let err = toml::from_str::<Doc>(&text).unwrap_err().to_string();
            assert!(
                err.contains("reserved word") && err.contains(&format!("{word:?}")),
                "{place}: {err}"
            );
        }
        let text = "[[realisation]]\nname = \"x\"\nplaces = [ { element = \"all\", attribute = \"norm\" } ]\n";
        assert!(toml::from_str::<Doc>(text).is_ok());
    }

    #[test]
    fn test_display_of_names_and_selectors() {
        assert_eq!(LevelSelector::All.to_string(), "all");
        assert_eq!(LevelSelector::try_from("corr".to_string()).unwrap().to_string(), "corr");
        assert_eq!(RealisationName::try_from("a-1".to_string()).unwrap().to_string(), "a-1");
        assert_eq!(LevelName::try_from("me:norm".to_string()).unwrap().to_string(), "me:norm");
    }

    #[test]
    fn test_view_realisation_json_parses_level_all_and_substitute() {
        let v: ViewRealisations =
            serde_json::from_str(r#"{"spelling":{"level":"norm"},"abbr":{"level":"all","substitute":true},"x":{}}"#)
                .unwrap();
        assert_eq!(v.len(), 3);
        let spelling = &v[&RealisationName::try_from("spelling".to_string()).unwrap()];
        assert_eq!(spelling.level, Some(LevelSelector::try_from("norm".to_string()).unwrap()));
        assert!(!spelling.substitute);
        let abbr = &v[&RealisationName::try_from("abbr".to_string()).unwrap()];
        assert_eq!(abbr.level, Some(LevelSelector::All));
        assert!(abbr.substitute);
    }

    #[test]
    fn test_view_realisation_json_unknown_key_refused() {
        assert!(serde_json::from_str::<ViewRealisations>(r#"{"spelling":{"levle":"norm"}}"#).is_err());
    }
}
