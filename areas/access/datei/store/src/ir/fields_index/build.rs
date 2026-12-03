//! The field build: every view with fields, in one transaction, into the
//! `field_*` tables.

use std::fmt;

use super::extract::Problem;

/// What a build wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildReport {
    /// Views with fields built.
    pub views: usize,
    /// `field_values` rows written.
    pub rows: u64,
    /// The values left out because they do not parse: the first 50, in
    /// order of view, unit position, field and value.
    pub problems: Vec<Problem>,
    /// How many more values were left out than `problems` lists.
    pub more_problems: usize,
}

/// One line per problem, as the CLI prints it.
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "left out: view '{}' / unit '{}' / field '{}': '{}'",
            self.view, self.label, self.field, self.value
        )
    }
}
