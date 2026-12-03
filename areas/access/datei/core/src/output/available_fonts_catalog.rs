//! Available web-fonts catalog (render-time lookup).
//!
//! The catalog is the CDN entries of the embedded
//! `resources/available_fonts.json` (`{ "name": "...", "href": "..." }`,
//! the `href` being the stylesheet URL) plus the families bundled into
//! the binary (see [`super::bundled_fonts`]), which are linked to the
//! host server's own `{prefix}/fonts/…` URLs instead.
//!
//! Public surface (intentionally minimal):
//!
//! - [`is_available`] — is this family in the catalog?
//! - [`validate_and_dedup`] — normalise an adopted-fonts list.
//! - [`stylesheet_link`] — the stylesheet URL for a family name.
//! - [`sorted_families`] — case-preserved, alphabetically-sorted list of names for the info-page
//!   `<datalist>` autocomplete.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

use super::bundled_fonts;

/// Embedded list of CDN-hosted font families.
const FAMILIES_JSON: &[u8] = include_bytes!("../../resources/available_fonts.json");

/// One catalog entry as it appears in the JSON.
#[derive(Debug, Clone, Deserialize)]
struct FontEntry {
    name: String,
    href: String,
}

/// Case-insensitive name → `(catalog casing, href)`.
static ENTRIES: OnceLock<HashMap<String, (String, String)>> = OnceLock::new();

/// Case-preserved, alphabetically-sorted list of names.
static SORTED_FAMILIES: OnceLock<Vec<String>> = OnceLock::new();

fn entries() -> &'static HashMap<String, (String, String)> {
    ENTRIES.get_or_init(|| {
        load_entries_from_json_bytes(FAMILIES_JSON).unwrap_or_else(|e| {
            tracing::error!(
                error = %e,
                "available_fonts_catalog: failed to parse bundled fonts JSON; \
                 catalog will be empty for this process"
            );
            HashMap::new()
        })
    })
}

/// Case-preserved, alphabetically-sorted (case-insensitive) list of
/// the bundled font families. Used by the project-info page to
/// populate a `<datalist>` for the "Add a font" autocomplete input.
///
/// Parses the bundled JSON once and caches the result.
pub fn sorted_families() -> &'static [String] {
    SORTED_FAMILIES
        .get_or_init(|| {
            let mut names = load_sorted_from_json_bytes(FAMILIES_JSON).unwrap_or_else(|e| {
                tracing::error!(
                    error = %e,
                    "available_fonts_catalog: failed to parse bundled fonts JSON \
                     for sorted list; datalist will list only the bundled families"
                );
                Vec::new()
            });
            names.extend(bundled_fonts::names().map(String::from));
            names.sort_by_key(|a| a.to_lowercase());
            names
        })
        .as_slice()
}

/// Parse the JSON into a `HashMap<lowercase_name, (name, href)>`.
///
/// Sorting is done by [`load_sorted_from_json_bytes`].
fn load_entries_from_json_bytes(bytes: &[u8]) -> Result<HashMap<String, (String, String)>, serde_json::Error> {
    let list: Vec<FontEntry> = serde_json::from_slice(bytes)?;
    Ok(list.into_iter().map(|e| (e.name.to_lowercase(), (e.name, e.href))).collect())
}

/// Parse the JSON into a case-preserved, case-insensitively-sorted
/// `Vec<String>` of family names.
fn load_sorted_from_json_bytes(bytes: &[u8]) -> Result<Vec<String>, serde_json::Error> {
    let list: Vec<FontEntry> = serde_json::from_slice(bytes)?;
    let mut names: Vec<String> = list.into_iter().map(|e| e.name).collect();
    names.sort_by_key(|a| a.to_lowercase());
    Ok(names)
}

/// The catalog casing of `name`, or `None` if it is not in the catalog.
/// Case-insensitive.
fn catalog_name(name: &str) -> Option<String> {
    bundled_fonts::canonical_name(name)
        .map(String::from)
        .or_else(|| entries().get(&name.to_lowercase()).map(|(n, _)| n.clone()))
}

/// Is `name` in the catalog? Case-insensitive.
pub fn is_available(name: &str) -> bool {
    catalog_name(name).is_some()
}

/// Validate and normalise an adopted-fonts list: trim each entry, drop
/// blanks, reject any name not in the catalog, store each under the
/// catalog's casing and de-duplicate case-insensitively. Returns
/// `Err(name)` naming the first uncataloged font — the whole call is
/// rejected, nothing is kept.
///
/// This is the gate the project-fonts write handler applies before
/// persisting the list to `project_meta.adopted_fonts_json`.
pub fn validate_and_dedup(fonts: Vec<String>) -> Result<Vec<String>, String> {
    use std::collections::HashSet;

    let mut seen_lower: HashSet<String> = HashSet::new();
    let mut cleaned: Vec<String> = Vec::with_capacity(fonts.len());
    for raw in fonts {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(name) = catalog_name(trimmed) else {
            return Err(trimmed.to_string());
        };
        if seen_lower.insert(name.to_lowercase()) {
            cleaned.push(name);
        }
    }
    Ok(cleaned)
}

/// Stylesheet URL for `name`: a bundled family is served under
/// `{prefix}/fonts/`, a CDN family links its catalog `href`; `None` for
/// a name not in the catalog.
pub fn stylesheet_link(name: &str, prefix: &str) -> Option<String> {
    bundled_fonts::stylesheet_href(name, prefix)
        .or_else(|| entries().get(&name.to_lowercase()).map(|(_, href)| href.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_available_finds_eb_garamond() {
        assert!(is_available("EB Garamond"));
    }

    #[test]
    fn is_available_finds_junicode() {
        // Junicode is a bundled family, not a JSON entry.
        assert!(is_available("Junicode"));
    }

    #[test]
    fn is_available_is_case_insensitive() {
        assert!(is_available("eb garamond"));
        assert!(is_available("EB GARAMOND"));
        assert!(is_available("Eb GaRaMoNd"));
        assert!(is_available("junicode"));
        assert!(is_available("JUNICODE"));
    }

    #[test]
    fn is_available_rejects_empty_and_garbage() {
        assert!(!is_available(""));
        assert!(!is_available("DefinitelyNotAFontName123"));
    }

    #[test]
    fn stylesheet_link_for_cdn_font_is_its_catalog_href() {
        assert_eq!(
            stylesheet_link("EB Garamond", "/p").as_deref(),
            Some("https://fonts.googleapis.com/css2?family=EB+Garamond&display=swap")
        );
        assert_eq!(
            stylesheet_link("eb garamond", "").as_deref(),
            stylesheet_link("EB Garamond", "").as_deref()
        );
    }

    #[test]
    fn stylesheet_link_for_bundled_font_is_under_the_prefix() {
        let href = stylesheet_link("Junicode", "/p").expect("bundled");
        assert!(href.starts_with("/p/fonts/junicode."), "{href}");
        assert!(href.ends_with(".css"), "{href}");
    }

    #[test]
    fn stylesheet_link_for_uncataloged_name_is_none() {
        assert_eq!(stylesheet_link("DefinitelyNotAFontName123", ""), None);
    }

    #[test]
    fn validate_and_dedup_stores_catalog_casing() {
        let out = validate_and_dedup(vec!["roboto mono".into(), "eb garamond".into(), "ROBOTO MONO".into()])
            .expect("cataloged");
        assert_eq!(out, vec!["Roboto Mono".to_string(), "EB Garamond".to_string()]);
    }

    #[test]
    fn load_entries_from_json_bytes_parses_minimal_payload() {
        let bytes = br#"[
            {"name":"Inter","href":"https://example.com/inter.css"},
            {"name":"Junicode","href":"https://example.com/junicode.css"}
        ]"#;
        let map = load_entries_from_json_bytes(bytes).expect("parses");
        assert_eq!(
            map.get("inter"),
            Some(&("Inter".to_string(), "https://example.com/inter.css".to_string()))
        );
        assert_eq!(
            map.get("junicode").map(|(_, href)| href.as_str()),
            Some("https://example.com/junicode.css")
        );
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn load_entries_from_json_bytes_rejects_non_array() {
        let bytes = br#"{"not": "an array"}"#;
        assert!(load_entries_from_json_bytes(bytes).is_err());
    }

    #[test]
    fn load_entries_from_json_bytes_rejects_missing_href() {
        let bytes = br#"[{"name":"Inter"}]"#;
        assert!(load_entries_from_json_bytes(bytes).is_err());
    }

    #[test]
    fn sorted_families_is_non_empty_and_case_preserved() {
        let list = sorted_families();
        assert!(!list.is_empty(), "sorted catalog must be non-empty");
        assert!(
            list.iter().any(|s| s == "EB Garamond"),
            "sorted catalog must preserve original casing"
        );
        assert!(list.iter().any(|s| s == "Junicode"), "sorted catalog must include Junicode");
    }

    #[test]
    fn sorted_families_is_alphabetical_case_insensitive() {
        let list = sorted_families();
        for window in list.windows(2) {
            let a = window[0].to_lowercase();
            let b = window[1].to_lowercase();
            assert!(
                a <= b,
                "sorted_families must be case-insensitively sorted: {:?} > {:?}",
                window[0],
                window[1]
            );
        }
    }

    #[test]
    fn no_json_entry_is_a_bundled_family() {
        let names = load_sorted_from_json_bytes(FAMILIES_JSON).expect("parses");
        for bundled in bundled_fonts::names() {
            assert!(
                !names.iter().any(|n| n.eq_ignore_ascii_case(bundled)),
                "{bundled} is bundled and must not be a CDN entry"
            );
        }
    }

    #[test]
    fn load_sorted_from_json_bytes_preserves_casing_and_sorts() {
        let bytes = br#"[
            {"name":"Roboto","href":"x"},
            {"name":"EB Garamond","href":"x"},
            {"name":"abel","href":"x"},
            {"name":"ABeeZee","href":"x"}
        ]"#;
        let list = load_sorted_from_json_bytes(bytes).expect("parses");
        assert_eq!(
            list,
            vec!["ABeeZee", "abel", "EB Garamond", "Roboto"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        );
    }

    /// CI gate: the bundled `resources/available_fonts.json` must
    /// parse cleanly. The runtime `entries()` falls back to an empty
    /// map on parse error (so the binary still serves), but that
    /// fallback would silently report every font as uncataloged and
    /// flood the console with warnings on every preview render.
    /// Catch a malformed catalog at test time instead.
    #[test]
    fn bundled_catalog_parses_and_is_non_empty() {
        let map =
            load_entries_from_json_bytes(FAMILIES_JSON).expect("bundled resources/available_fonts.json must parse");
        assert!(!map.is_empty(), "bundled catalog must contain at least one family");
        assert!(map.contains_key("eb garamond"), "bundled catalog missing 'EB Garamond'");
    }
}
