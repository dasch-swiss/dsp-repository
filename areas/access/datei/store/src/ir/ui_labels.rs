//! The words of the presenter's own controls — paging, the finder, the side
//! panel, the search's name — a project may set in its language
//! (`[project.ui_labels]`, stored as `project_meta.ui_labels_json`). Each
//! key the project leaves out keeps its English default. A label written
//! with `{placeholders}` is a template; only its own placeholders are
//! allowed. See `docs/src/datei/viewer.md`.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::error::IrError;

macro_rules! ui_labels {
    ($($(#[$doc:meta])* $key:ident = $default:literal $(, [$($placeholder:literal),*])?;)*) => {
        /// The project's labels for the presenter's controls; an absent key
        /// keeps its English default.
        #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct UiLabels {
            $(
                $(#[$doc])*
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $key: Option<String>,
            )*
        }

        impl UiLabels {
            /// Every label at its default, for a `static`.
            pub const DEFAULT: UiLabels = UiLabels { $($key: None,)* };

            $(
                $(#[$doc])*
                pub fn $key(&self) -> &str {
                    self.$key.as_deref().unwrap_or($default)
                }
            )*

            /// Each set label: its key, its text and the placeholders it may use.
            fn set(&self) -> Vec<(&'static str, &str, &'static [&'static str])> {
                let mut set = Vec::new();
                $(
                    if let Some(text) = &self.$key {
                        set.push((stringify!($key), text.as_str(), &[$($($placeholder),*)?][..]));
                    }
                )*
                set
            }
        }
    };
}

ui_labels! {
    /// The accessible name of the unit navigation's step back.
    previous_unit = "Previous";
    /// The accessible name of the unit navigation's step forward.
    next_unit = "Next";
    /// Read before the unit's label as the accessible name of the reading text.
    edition_text = "Edition text";
    /// The link from a search hit's reading page back to its results.
    back_to_results = "Back to results";
    /// The control that opens the side panel.
    open_panel = "Open side panel";
    /// The control that closes the side panel.
    close_panel = "Close side panel";
    /// The search's name: its header link, its page's heading and its
    /// submit button.
    search = "Search";
    /// The finder's order control.
    sort_by = "Sort by";
    ascending = "ascending";
    descending = "descending";
    /// The finder's control that shows its filters.
    show_filters = "Show filters";
    /// Read after the number of set filters, beside `show_filters`.
    filters_set = "set";
    /// The finder's control that hides its filters.
    hide_filters = "Hide filters";
    /// A range filter's lower bound.
    range_from = "from";
    /// A range filter's upper bound.
    range_to = "to";
    /// The values a range filter's field takes in the edition.
    range_span = "{low} – {high} in this edition. Press Enter to apply.", ["low", "high"];
    /// A list's place among its pages.
    page_of = "Page {number} of {count}", ["number", "count"];
    /// The accessible name of the paging of `{title}`.
    pages_of = "Pages of {title}", ["title"];
    /// The accessible name of the step to the previous page of `{title}`.
    previous_page = "Previous page of {title}", ["title"];
    /// The accessible name of the step to the next page of `{title}`.
    next_page = "Next page of {title}", ["title"];
    /// Read before a table group's own name on the control that opens and
    /// closes the group.
    entries_of = "Entries of";
}

/// `template` with each `{name}` of `values` replaced by its value.
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    values.iter().fold(template.to_string(), |text, (name, value)| {
        text.replace(&format!("{{{name}}}"), value)
    })
}

/// Refuse a blank label, and a placeholder its key does not define.
pub fn validate(labels: &UiLabels) -> Result<(), IrError> {
    for (key, text, placeholders) in labels.set() {
        let refuse = |problem: String| IrError::InvalidConfig(format!("ui_labels: {key}: {problem}"));
        if text.trim().is_empty() {
            return Err(refuse("the label is blank".into()));
        }
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('}') else { break };
            let name = &after[..close];
            if !placeholders.contains(&name) {
                return Err(refuse(match placeholders {
                    [] => format!("{{{name}}} is no placeholder; this label takes none"),
                    _ => format!("{{{name}}} is no placeholder; it takes {}", braced(placeholders)),
                }));
            }
            rest = &after[close + 1..];
        }
    }
    Ok(())
}

fn braced(names: &[&str]) -> String {
    names.iter().map(|n| format!("{{{n}}}")).collect::<Vec<_>>().join(", ")
}

/// The project's labels; all defaults when no row is stored.
pub fn read(conn: &Connection) -> Result<UiLabels, IrError> {
    let row: Option<String> = conn
        .query_row("SELECT value FROM project_meta WHERE key = 'ui_labels_json'", [], |r| r.get(0))
        .optional()?;
    Ok(match row {
        Some(json) => serde_json::from_str(&json)?,
        None => UiLabels::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_label_keeps_its_default() {
        let labels = UiLabels {
            hide_filters: Some("Filter ausblenden".into()),
            ..UiLabels::default()
        };
        assert_eq!(labels.hide_filters(), "Filter ausblenden");
        assert_eq!(labels.show_filters(), "Show filters");
    }

    #[test]
    fn fill_replaces_each_placeholder() {
        let labels = UiLabels {
            page_of: Some("Seite {number} von {count}".into()),
            ..UiLabels::default()
        };
        assert_eq!(fill(labels.page_of(), &[("number", "1"), ("count", "179")]), "Seite 1 von 179");
    }

    #[test]
    fn validate_refuses_a_blank_label_and_a_foreign_placeholder() {
        let blank = UiLabels { search: Some("  ".into()), ..UiLabels::default() };
        assert!(validate(&blank).unwrap_err().to_string().contains("search: the label is blank"));
        let foreign = UiLabels { page_of: Some("Seite {n}".into()), ..UiLabels::default() };
        let message = validate(&foreign).unwrap_err().to_string();
        assert!(
            message.contains("{n} is no placeholder; it takes {number}, {count}"),
            "{message}"
        );
        let none = UiLabels { search: Some("Suche {x}".into()), ..UiLabels::default() };
        assert!(validate(&none).unwrap_err().to_string().contains("this label takes none"));
        let fine = UiLabels {
            page_of: Some("Seite {number} von {count}".into()),
            ..UiLabels::default()
        };
        validate(&fine).unwrap();
    }
}
