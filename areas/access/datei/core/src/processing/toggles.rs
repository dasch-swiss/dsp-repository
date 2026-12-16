//! Per-view reader toggles (`view.toggles`): normalisation and validation.
//!
//! A toggle's URL parameter is `datei-{name}`, a namespace no product
//! parameter uses.

use std::collections::HashSet;

use crate::config::{Toggle, ToggleOption};
use crate::prefix::TOGGLE_ATTR_PREFIX;

/// Reserved as an option name for every toggle: it is the state of an
/// unchecked one-option (checkbox) toggle.
pub const RESERVED_OPTION: &str = "off";

/// A toggle rejected by [`normalize`] or [`validate`].
#[derive(Debug, Clone, thiserror::Error)]
#[error("toggle {toggle:?}: {message}")]
pub struct ToggleError {
    pub toggle: String,
    pub message: String,
}

impl ToggleError {
    fn new(toggle: &str, message: impl Into<String>) -> Self {
        Self { toggle: toggle.to_string(), message: message.into() }
    }
}

/// Trim every name, label and default.
pub fn normalize(toggles: Vec<Toggle>) -> Vec<Toggle> {
    toggles
        .into_iter()
        .map(|t| {
            let Toggle { name, label, options, default } = t;
            Toggle {
                name: name.trim().to_string(),
                label: label.trim().to_string(),
                options: options
                    .into_iter()
                    .map(|o| ToggleOption {
                        name: o.name.trim().to_string(),
                        label: o.label.trim().to_string(),
                        levels: o.levels,
                    })
                    .collect(),
                default: default.map(|d| d.trim().to_string()),
            }
        })
        .collect()
}

/// Toggle names are lowercase-only because they become HTML attribute names
/// (`data-datei-toggle-{name}`), which ignore case; option names keep case
/// because they are URL and attribute values (e.g. witness sigla `H1`).
fn name_ok(name: &str, upper: bool) -> bool {
    !name.is_empty()
        && name.chars().all(|c| {
            c.is_ascii_digit() || c == '_' || c == '-' || c.is_ascii_lowercase() || (upper && c.is_ascii_uppercase())
        })
}

/// Check a normalised list.
pub fn validate(toggles: &[Toggle]) -> Result<(), ToggleError> {
    let mut seen = HashSet::new();
    for t in toggles {
        let name = t.name.as_str();
        if !name_ok(name, false) {
            return Err(ToggleError::new(name, "name must match [a-z0-9_-]+"));
        }
        if !seen.insert(name) {
            return Err(ToggleError::new(name, "name is used by more than one toggle"));
        }
        if t.label.is_empty() {
            return Err(ToggleError::new(name, "`label` is required"));
        }
        if t.options.is_empty() {
            return Err(ToggleError::new(name, "needs at least one option"));
        }
        let mut option_names = HashSet::new();
        for o in &t.options {
            if !name_ok(&o.name, true) {
                return Err(ToggleError::new(
                    name,
                    format!("option name {:?} must match [A-Za-z0-9_-]+", o.name),
                ));
            }
            if o.name == RESERVED_OPTION {
                return Err(ToggleError::new(name, format!("option name {RESERVED_OPTION:?} is reserved")));
            }
            if !option_names.insert(o.name.as_str()) {
                return Err(ToggleError::new(name, format!("option name {:?} is used twice", o.name)));
            }
            if o.label.is_empty() {
                return Err(ToggleError::new(name, format!("option {:?} needs a `label`", o.name)));
            }
        }
        match (&t.default, t.options.len()) {
            (Some(_), 1) => {
                return Err(ToggleError::new(name, "a one-option toggle must not name a `default`"));
            }
            (None, n) if n > 1 => {
                return Err(ToggleError::new(name, "a toggle with several options must name a `default`"));
            }
            (Some(d), _) if !option_names.contains(d.as_str()) => {
                return Err(ToggleError::new(name, format!("`default` {d:?} is not one of the options")));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The leading `[data-datei-toggle-{name}="{state}"]` of a selector as
/// `(name, state, text after the closing bracket)`; `None` when the selector
/// does not start with one. Lexical only. HTML attribute names are
/// case-insensitive, so the prefix is too.
pub fn lex_state_prefix(selector: &str) -> Option<Result<(&str, &str, &str), String>> {
    let head = format!("[{TOGGLE_ATTR_PREFIX}");
    selector
        .get(..head.len())
        .is_some_and(|h| h.eq_ignore_ascii_case(&head))
        .then(|| {
            let bad = || "a state prefix must read [attr=\"state\"]".to_string();
            let (name, after) = selector[head.len()..].split_once("=\"").ok_or_else(bad)?;
            let (state, after) = after.split_once("\"]").ok_or_else(bad)?;
            Ok((name, state, after))
        })
}

/// Split the one leading state prefix `[data-datei-toggle-{name}="{state}"]`
/// off a style selector and check it against the view's `toggles`: `name`
/// is a toggle, `state` one of its options or `off` for a one-option
/// toggle. Returns the selector to check against the element grammar. The
/// prefix must be followed by whitespace; it occurs nowhere else.
pub fn split_state_prefix<'a>(toggles: &[Toggle], selector: &'a str) -> Result<&'a str, String> {
    let rest = match lex_state_prefix(selector).transpose()? {
        Some((name, state, after)) => {
            let toggle = toggles
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| format!("the view has no toggle {name:?}"))?;
            let one_option = toggle.options.len() == 1;
            if !(toggle.options.iter().any(|o| o.name == state) || (one_option && state == RESERVED_OPTION)) {
                return Err(format!("toggle {name:?} has no state {state:?}"));
            }
            if !after.starts_with(char::is_whitespace) {
                return Err("a state prefix must be followed by a space and the selector".into());
            }
            after.trim_start()
        }
        None => selector,
    };
    if rest.to_ascii_lowercase().contains(&TOGGLE_ATTR_PREFIX.to_ascii_lowercase()) {
        return Err("a toggle state may only be the one leading prefix of the selector".to_string());
    }
    Ok(rest)
}

#[cfg(test)]
mod prefix_tests {
    use super::*;

    fn toggle(name: &str, options: &[&str]) -> Toggle {
        Toggle {
            name: name.into(),
            label: name.into(),
            options: options
                .iter()
                .map(|o| ToggleOption {
                    name: (*o).into(),
                    label: (*o).into(),
                    levels: Default::default(),
                })
                .collect(),
            default: (options.len() > 1).then(|| options[0].to_string()),
        }
    }

    fn toggles() -> Vec<Toggle> {
        vec![toggle("notes", &["on"]), toggle("script", &["roman", "fraktur"])]
    }

    #[test]
    fn a_valid_leading_prefix_is_split_off() {
        let t = toggles();
        let sel = |s: &str| format!("[{TOGGLE_ATTR_PREFIX}{s}");
        assert_eq!(
            split_state_prefix(&t, &format!("{}\"fraktur\"] tei-p", sel("script="))),
            Ok("tei-p")
        );
        assert_eq!(
            split_state_prefix(&t, &format!("{}\"off\"]  tei-p", sel("notes="))),
            Ok("tei-p")
        );
        assert_eq!(split_state_prefix(&t, "tei-p"), Ok("tei-p"));
    }

    #[test]
    fn an_unknown_toggle_or_state_is_refused() {
        let t = toggles();
        let p = |n: &str, s: &str| format!("[{TOGGLE_ATTR_PREFIX}{n}=\"{s}\"] tei-p");
        assert!(split_state_prefix(&t, &p("nope", "on")).is_err());
        assert!(split_state_prefix(&t, &p("script", "gothic")).is_err());
        assert!(split_state_prefix(&t, &p("script", "off")).is_err());
    }

    #[test]
    fn a_prefix_anywhere_but_the_start_or_twice_is_refused() {
        let t = toggles();
        let one = format!("[{TOGGLE_ATTR_PREFIX}notes=\"on\"]");
        assert!(split_state_prefix(&t, &format!("tei-p {one}")).is_err());
        assert!(split_state_prefix(&t, &format!("tei-p{one}")).is_err());
        assert!(split_state_prefix(&t, &format!("{one} {one} tei-p")).is_err());
        assert!(split_state_prefix(&t, &format!("{one}tei-p")).is_err());
    }

    #[test]
    fn the_attribute_prefix_is_matched_case_insensitively() {
        let t = toggles();
        let upper = format!("[{}NOTES=\"on\"] tei-p", TOGGLE_ATTR_PREFIX.to_uppercase());
        assert_eq!(split_state_prefix(&t, &upper), Ok("tei-p"));
        let one = format!("[{TOGGLE_ATTR_PREFIX}notes=\"on\"]");
        let again = format!("{one} tei-p {}", one.to_uppercase());
        assert!(split_state_prefix(&t, &again).is_err());
        let twice = format!("{one} {} tei-p", one.to_uppercase());
        assert!(split_state_prefix(&t, &twice).is_err());
    }

    #[test]
    fn a_slot_scoped_row_keeps_its_prefix_and_still_splits() {
        use crate::ir::selector_tokens::rewrite_variant_slot_scope;
        let t = toggles();
        let row = format!("[{TOGGLE_ATTR_PREFIX}notes=\"on\"] tei-ab");
        let scoped = rewrite_variant_slot_scope(&row, Some("links")).unwrap();
        assert!(scoped.starts_with('['));
        assert_eq!(split_state_prefix(&t, &scoped), Ok("tei-ab.datei-slot-links"));
        let unscoped = rewrite_variant_slot_scope(&scoped, None).unwrap();
        assert_eq!(unscoped, row);
        assert_eq!(split_state_prefix(&t, &unscoped), Ok("tei-ab"));
    }
}
