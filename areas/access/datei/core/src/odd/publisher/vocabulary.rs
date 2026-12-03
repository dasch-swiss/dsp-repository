//! Publisher vocabulary — the single source of truth for
//! `datei-behaviour-…` / `datei-level-…` marker prefixes and the Publisher
//! Behaviour vocabulary.
//!
//! Every other Publisher-specific spelling must come from here so a
//! future Publisher breaking change touches exactly this file plus its
//! tests.

use crate::prefix::{BEHAVIOUR_PREFIX, LEVEL_PREFIX};

/// Build the behaviour marker class name for a given behaviour string.
pub fn behaviour_class(behaviour: &str) -> String {
    format!("{BEHAVIOUR_PREFIX}{behaviour}")
}

/// Build the level marker class name for a given level number.
pub fn level_class(level: u32) -> String {
    format!("{LEVEL_PREFIX}{level}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_are_stable() {
        assert!(behaviour_class("").starts_with("datei-behaviour-"));
        assert!(level_class(0).starts_with("datei-level-"));
    }

    #[test]
    fn behaviour_class_composes() {
        assert_eq!(behaviour_class("heading"), "datei-behaviour-heading");
        assert_eq!(behaviour_class("block"), "datei-behaviour-block");
        assert_eq!(behaviour_class("omit"), "datei-behaviour-omit");
    }

    #[test]
    fn level_class_composes() {
        assert_eq!(level_class(1), "datei-level-1");
        assert_eq!(level_class(2), "datei-level-2");
        assert_eq!(level_class(42), "datei-level-42");
    }
}
