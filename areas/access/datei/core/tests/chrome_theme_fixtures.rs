//! The theme fixtures under `tests/fixtures/themes/` against the chrome
//! contract: the coverage fixture sets every token and selects every part
//! with its states; every valid fixture passes both the JSON Schema and
//! `validate` without a report; every `invalid-{break}` fixture fails both,
//! the latter with exactly the break its name says. A change to the
//! contract that breaks a theme fails here. An invalid fixture writes the
//! contract's fingerprint as `CURRENT`, so it keeps failing for its own
//! break alone.

use std::path::{Path, PathBuf};

use datei_core::chrome_contract::{fingerprint, json_schema, Part, TOKENS};
use datei_core::chrome_theme::{validate, ThemeReport};

fn fixtures() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/themes");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("fixtures dir")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    paths.sort();
    paths
}

fn is_invalid(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("invalid-"))
}

fn theme(path: &Path) -> toml::Table {
    let text = std::fs::read_to_string(path).expect("read");
    toml::from_str(&text.replace("\"CURRENT\"", &format!("\"{}\"", fingerprint()))).expect("toml")
}

/// The one report the fixture `invalid-{name}.toml` yields.
fn named_break(name: &str, report: &ThemeReport) -> bool {
    match name {
        "unknown-token" => matches!(report, ThemeReport::UnknownToken(_)),
        "wrong-type" => matches!(report, ThemeReport::WrongType { .. }),
        "unknown-key" => matches!(report, ThemeReport::Malformed { .. }),
        "font-outside-catalog" => matches!(report, ThemeReport::FontOutsideCatalog { .. }),
        "non-http-home-url" => matches!(report, ThemeReport::NonHttpHomeUrl(_)),
        "fingerprint-differs" => matches!(report, ThemeReport::FingerprintDiffers { .. }),
        "fingerprint-missing" => matches!(report, ThemeReport::FingerprintMissing { .. }),
        other => panic!("invalid-{other}.toml names no break this test knows"),
    }
}

/// The attribute selectors written right after `selected` in `line`: the
/// rest of its compound selector.
fn compound_after<'a>(line: &'a str, selected: &str) -> Vec<&'a str> {
    line.match_indices(selected)
        .map(|(at, _)| {
            let rest = &line[at + selected.len()..];
            let mut end = 0;
            while rest[end..].starts_with('[') {
                end += rest[end..].find(']').expect("closing bracket") + 1;
            }
            &rest[..end]
        })
        .collect()
}

fn passes_schema(theme: &toml::Table) -> bool {
    let validator = jsonschema::validator_for(&json_schema()).expect("schema compiles");
    validator.is_valid(&serde_json::to_value(theme).expect("json"))
}

#[test]
fn the_coverage_fixture_sets_every_token_and_selects_every_part_with_its_states() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/themes/coverage.toml");
    let theme = theme(&path);
    let tokens = theme["tokens"].as_table().expect("tokens");
    for token in TOKENS {
        assert!(tokens.contains_key(token.name), "coverage.toml sets no {}", token.name);
    }
    let css = theme["css"].as_str().expect("css");
    for part in Part::ALL {
        let selected = format!(r#"[data-datei-part~="{}"]"#, part.name());
        assert!(css.contains(&selected), "coverage.toml selects no {}", part.name());
        for state in part.states() {
            let own = format!("[{}", state.attribute());
            let with_state = css
                .lines()
                .flat_map(|line| compound_after(line, &selected))
                .any(|compound| compound.contains(&own));
            assert!(
                with_state,
                "coverage.toml selects {} without {}",
                part.name(),
                state.attribute()
            );
        }
    }
}

#[test]
fn every_valid_fixture_passes_the_schema_and_validates_without_a_report() {
    let valid: Vec<PathBuf> = fixtures().into_iter().filter(|p| !is_invalid(p)).collect();
    assert!(!valid.is_empty(), "the valid fixtures are found");
    for path in valid {
        let theme = theme(&path);
        assert!(passes_schema(&theme), "{} fails the schema", path.display());
        let (_, reports) = validate(&theme);
        assert_eq!(reports, vec![], "{}", path.display());
    }
}

#[test]
fn every_invalid_fixture_fails_the_schema_and_validates_with_a_break() {
    let invalid: Vec<PathBuf> = fixtures().into_iter().filter(|p| is_invalid(p)).collect();
    assert!(!invalid.is_empty(), "the invalid fixtures are found");
    for path in invalid {
        let theme = theme(&path);
        assert!(!passes_schema(&theme), "{} passes the schema", path.display());
        let (_, reports) = validate(&theme);
        let name = path.file_stem().unwrap().to_str().unwrap();
        let name = name.strip_prefix("invalid-").unwrap();
        assert!(
            matches!(reports.as_slice(), [report] if report.is_break() && named_break(name, report)),
            "{}: {reports:#?}",
            path.display()
        );
    }
}
