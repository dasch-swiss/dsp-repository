//! A plain text folded into tokens as the search folds a query.

use super::chars::{tokenize, CharClasses, Flat, Target};
use super::forms::Substitutions;
use crate::ir::search_profile::SearchProfile;
use crate::ir::types::NodeId;

/// Folds a text into tokens as the search profile folds a query: its
/// token characters, case folded, marks stripped, substitutions applied.
/// A feature that matches typed text against labels or values folds both
/// with it, so they compare as the search compares.
pub struct TextFolder {
    classes: CharClasses,
    substitutions: Substitutions,
}

impl TextFolder {
    pub fn new(profile: &SearchProfile) -> Self {
        TextFolder {
            classes: CharClasses::new(&profile.chars),
            substitutions: Substitutions::new(&profile.substitution),
        }
    }

    /// `text`'s tokens, in their normalized form.
    pub fn fold(&self, text: &str) -> Vec<String> {
        let input = [Flat::Text {
            node: NodeId(0),
            doc_order: 0,
            text,
            char_offset: 0,
            ancestor_set_id: 0,
            target: Target::Both,
        }];
        tokenize(&self.classes, &input, &self.substitutions)
            .into_iter()
            .map(|t| t.normalized)
            .collect()
    }
}
