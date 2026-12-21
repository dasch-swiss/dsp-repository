//! TEI P5 content models: whether an element's content is mixed (admits
//! text) or element-only.
//!
//! The table `resources/tei-content-models.json` covers every element of
//! every TEI P5 release with a compiled specification. Each element takes
//! its class from the latest release that defines it, so an element a later
//! release removed keeps its class; each entry also names that release and
//! every release that defines the element, which only the generator and the
//! tests read. The table is derived from TEI P5's `p5subset.xml`, one
//! compiled specification per release. The table is generated data; it is
//! not edited by hand. It is data for the
//! whitespace defaults at load (`docs/src/datei/whitespace.md`); an
//! edition that uses an element against its class is loaded by the class all
//! the same.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Deserialize;

use super::types::{ContentModel, WhitespaceConfig};

const TABLE_JSON: &str = include_str!("../../resources/tei-content-models.json");

/// An element's class in the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Class {
    Mixed,
    ElementOnly,
    Empty,
}

#[derive(Deserialize)]
struct Entry {
    class: Class,
}

static TABLE: LazyLock<HashMap<String, Entry>> =
    LazyLock::new(|| serde_json::from_str(TABLE_JSON).expect("the embedded content-model table is valid JSON"));

/// Whether an element named `local_name` has element-only content. The
/// operator's content model in `config`, by local name in any namespace,
/// comes first. Otherwise a TEI element (`in_tei_namespace`) takes the
/// table's class, where a content model admitting no text, or nothing at
/// all, is element-only; an element the table does not know, or outside
/// the TEI namespace, is mixed.
pub fn is_element_only(config: &WhitespaceConfig, local_name: &str, in_tei_namespace: bool) -> bool {
    match config.content_model.get(local_name) {
        Some(model) => *model == ContentModel::ElementOnly,
        None => in_tei_namespace && table_is_element_only(local_name),
    }
}

fn table_is_element_only(local_name: &str) -> bool {
    TABLE.get(local_name).is_some_and(|entry| entry.class != Class::Mixed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_element_only(name: &str) -> bool {
        super::is_element_only(&WhitespaceConfig::default(), name, true)
    }

    #[test]
    fn the_operators_content_model_wins_and_a_foreign_element_is_mixed() {
        let config = WhitespaceConfig {
            content_model: [("p".to_string(), ContentModel::ElementOnly)].into(),
            ..WhitespaceConfig::default()
        };
        assert!(super::is_element_only(&config, "p", true));
        assert!(!super::is_element_only(&config, "div", false));
    }

    #[test]
    fn an_element_tei_does_not_define_is_mixed() {
        assert!(!is_element_only("projectOwnElement"));
    }

    #[test]
    fn mixed_elements() {
        for name in ["p", "hi", "del", "l", "ab", "bibl", "persName", "rdg", "w"] {
            assert!(!is_element_only(name), "{name} is mixed");
        }
    }

    #[test]
    fn element_only_elements() {
        for name in [
            "div",
            "lg",
            "choice",
            "subst",
            "app",
            "correspAction",
            "msIdentifier",
            "listBibl",
        ] {
            assert!(is_element_only(name), "{name} is element-only");
        }
    }

    #[test]
    fn an_empty_element_counts_as_element_only() {
        assert_eq!(TABLE["lb"].class, Class::Empty);
        assert!(is_element_only("lb"));
    }

    #[test]
    fn a_removed_element_keeps_its_class() {
        assert!(is_element_only("relationGrp"));
    }

    #[test]
    fn an_unknown_element_is_mixed() {
        assert!(!is_element_only("notATeiElement"));
    }

    #[test]
    fn an_element_takes_the_class_of_its_latest_release() {
        let class = |name: &str| TABLE[name].class;
        assert_eq!(class("graphic"), Class::ElementOnly);
        assert_eq!(class("space"), Class::ElementOnly);
        assert_eq!(class("zone"), Class::Mixed);
        assert_eq!(class("f"), Class::Mixed);
    }

    #[test]
    fn the_table_covers_every_release() {
        #[derive(Deserialize)]
        struct Tagged {
            class: Class,
            defined_in: Vec<String>,
        }
        let table: HashMap<String, Tagged> = serde_json::from_str(TABLE_JSON).unwrap();
        assert_eq!(table.len(), 599);
        let latest = |class| {
            table
                .values()
                .filter(|t| t.class == class && t.defined_in.iter().any(|r| r == "4.12.0"))
                .count()
        };
        assert_eq!(latest(Class::Mixed), 274);
        assert_eq!(latest(Class::ElementOnly), 261);
        assert_eq!(latest(Class::Empty), 52);
    }
}
