//! Per-milestone-kind propagation presets and `<milestone>` `@unit`
//! kind-token normalisation.
//!
//! These are the code-level defaults for the Milestone handling feature
//! every milestone kind defaults to `none` (no
//! propagation) — the user opts a kind into propagation explicitly in
//! the milestone handling configuration. The per-kind override table lets specific
//! kinds carry a different default when needed; it is empty today.

use crate::config::PropagationMode;

/// Per-kind propagation preset overrides. Kinds absent from this table
/// use the default returned by [`milestone_propagation_preset`]
/// ([`PropagationMode::None`]). Keys are lowercase element names.
///
/// Empty today: all kinds default to `none`. Add an entry here to give a
/// specific kind a different code-level default.
pub static MILESTONE_PROPAGATION_PRESETS: &[(&str, PropagationMode)] = &[];

/// The default propagation mode for a milestone `kind`.
///
/// Every kind defaults to [`PropagationMode::None`] unless listed in
/// [`MILESTONE_PROPAGATION_PRESETS`]. `kind` may be a bare element name
/// (`pb`, `handshift`, …) or a `<milestone>` per-unit kind
/// (`milestone-chapter`); the latter resolves via its base element name
/// `milestone`. Case-insensitive, mirroring
/// [`crate::tei::get_element_def`].
pub fn milestone_propagation_preset(kind: &str) -> PropagationMode {
    let lower = kind.to_lowercase();
    // `<milestone>` per-unit kinds (`milestone-{unit}`) resolve via the
    // base element name.
    let base = if lower == "milestone" || lower.starts_with("milestone-") {
        "milestone"
    } else {
        lower.as_str()
    };
    MILESTONE_PROPAGATION_PRESETS
        .iter()
        .find(|(k, _)| *k == base)
        .map(|(_, m)| *m)
        .unwrap_or(PropagationMode::None)
}

/// Normalise a `<milestone>` `@unit` value into a
/// `validate_element_name`-safe token (strict `[a-z0-9-]`), for use both
/// as the `kind` segment of the `milestone_prop.{kind}.*` view-config key
/// and as the emitted `data-ms-milestone-{unit}-{attr}` attribute name.
///
/// - Lowercases ASCII.
/// - Maps every maximal run of characters NOT in `[a-z0-9]` to a single `-`, then trims
///   leading/trailing `-`.
/// - Returns `None` when the result is empty (the caller folds that into the unit-less kind
///   `milestone`).
pub fn normalise_milestone_unit_token(unit: &str) -> Option<String> {
    let mut out = String::with_capacity(unit.len());
    let mut pending_sep = false;
    for c in unit.chars() {
        let lc = c.to_ascii_lowercase();
        if lc.is_ascii_lowercase() || lc.is_ascii_digit() {
            if pending_sep && !out.is_empty() {
                out.push('-');
            }
            pending_sep = false;
            out.push(lc);
        } else {
            pending_sep = true;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// The milestone `kind` token for a `<milestone>` occurrence given its
/// `@unit` value (or absence). Returns `"milestone"` for a missing/empty
/// unit, else `"milestone-{normalised}"`.
pub fn milestone_kind_for_unit(unit: Option<&str>) -> String {
    match unit.and_then(normalise_milestone_unit_token) {
        Some(token) => format!("milestone-{token}"),
        None => "milestone".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_defaults_to_none() {
        // Empty preset table → every kind defaults to `none`; the user
        // opts a kind into propagation explicitly.
        for k in [
            "pb",
            "cb",
            "lb",
            "handshift",
            "handShift",
            "milestone",
            "gb",
            "fw",
            "ptr",
            "anchor",
            "link",
            "join",
            "alt",
        ] {
            assert_eq!(milestone_propagation_preset(k), PropagationMode::None, "{k}");
        }
    }

    #[test]
    fn preset_per_unit_kinds_inherit_milestone() {
        assert_eq!(milestone_propagation_preset("milestone-chapter"), PropagationMode::None);
        assert_eq!(milestone_propagation_preset("milestone-verse"), PropagationMode::None);
    }

    #[test]
    fn unit_token_basic() {
        assert_eq!(normalise_milestone_unit_token("chapter").as_deref(), Some("chapter"));
        assert_eq!(normalise_milestone_unit_token("Verse").as_deref(), Some("verse"));
    }

    #[test]
    fn unit_token_strips_unsafe_chars() {
        // Punctuation, spaces, non-ASCII all collapse to `-`.
        assert_eq!(normalise_milestone_unit_token("a.b").as_deref(), Some("a-b"));
        assert_eq!(normalise_milestone_unit_token("Kap. 1").as_deref(), Some("kap-1"));
        assert_eq!(normalise_milestone_unit_token("a/b/c").as_deref(), Some("a-b-c"));
        assert_eq!(normalise_milestone_unit_token("Kapitel²").as_deref(), Some("kapitel"));
    }

    #[test]
    fn unit_token_empty_is_none() {
        assert_eq!(normalise_milestone_unit_token(""), None);
        assert_eq!(normalise_milestone_unit_token("   "), None);
        assert_eq!(normalise_milestone_unit_token("./."), None);
        assert_eq!(normalise_milestone_unit_token("²³"), None);
    }

    #[test]
    fn kind_for_unit_folds_empty_to_bare() {
        assert_eq!(milestone_kind_for_unit(None), "milestone");
        assert_eq!(milestone_kind_for_unit(Some("")), "milestone");
        assert_eq!(milestone_kind_for_unit(Some("  ")), "milestone");
        assert_eq!(milestone_kind_for_unit(Some("chapter")), "milestone-chapter");
        assert_eq!(milestone_kind_for_unit(Some("Kap. 1")), "milestone-kap-1");
    }
}
