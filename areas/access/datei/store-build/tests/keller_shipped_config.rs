//! Keller's shipped configuration, `areas/deposit/vre-bridge/inputs/083C/datei.toml`, parses at the
//! current format, its project part applies, and its search profile and realisations read as the
//! project's search does. A change of DaTEI's configuration format needs the shipped file
//! regenerated, by a re-export or a re-convert.

use datei_store_build::config::realisation::PlaceKind;
use datei_store_build::ir::config_doc::{self, ConfigDoc};
use datei_store_build::ir::search_profile::RuleKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::TempDir;

const REGENERATE: &str =
    "The configuration format changed: regenerate areas/deposit/vre-bridge/inputs/083C/datei.toml \
     (re-export it or re-convert it) and commit it.";

fn shipped() -> ConfigDoc {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../deposit/vre-bridge/inputs/083C/datei.toml"
    );
    let text = std::fs::read_to_string(path).expect("the shipped configuration is a data dependency");
    ConfigDoc::parse(&text).unwrap_or_else(|e| panic!("{path} does not parse at the current format: {e}. {REGENERATE}"))
}

#[test]
fn test_keller_shipped_config_search_profile_and_realisations_read_as_the_projects_search_does() {
    let doc = shipped();
    let places: Vec<String> = doc
        .project
        .realisation
        .iter()
        .flat_map(|r| r.places())
        .map(|p| match p.kind() {
            PlaceKind::Value { attribute } => format!("{}/@{}", p.element().as_str(), attribute.as_str()),
            PlaceKind::Pair { forms } => {
                let forms: Vec<&str> = forms.iter().map(|f| f.as_str()).collect();
                format!("{}/{}", p.element().as_str(), forms.join("|"))
            }
            PlaceKind::Optional => p.element().as_str().to_string(),
        })
        .collect();
    assert_eq!(
        places,
        [
            "w/@norm",
            "choice/sic|corr",
            "choice/abbr|expan",
            "choice/orig|reg",
            "subst/del|add",
            "del",
            "add",
            "supplied",
            "surplus",
        ],
        "the shipped realisations differ; {REGENERATE}"
    );
    let profile = doc.project.search_profile.as_ref().expect("a stored profile");
    let choice = profile.rule.iter().find(|r| r.element == "choice").expect("choice rule");
    assert_eq!(choice.kind, RuleKind::Join);
    assert_eq!(choice.children.len(), 1, "`am` stays omitted; {REGENERATE}");
    assert!(
        profile.rule.iter().any(|r| r.element == "w" && r.kind == RuleKind::Split),
        "{REGENERATE}"
    );
    assert!(
        profile
            .rule
            .iter()
            .all(|r| !matches!(r.element.as_str(), "del" | "add" | "supplied" | "surplus")),
        "{REGENERATE}"
    );
}

#[test]
fn test_keller_shipped_config_project_part_applies() {
    let mut doc = shipped();
    config_doc::validate_definitions(&doc).unwrap_or_else(|e| panic!("invalid definitions: {e}. {REGENERATE}"));
    assert!(config_doc::realisation_report(&doc).findings.is_empty(), "{REGENERATE}");
    // The views bind the edition's files, which this test does not load.
    doc.views.clear();
    doc.project.tocs.clear();
    doc.project.registers.clear();
    doc.project.image_maps.clear();
    doc.project.header.clear();
    let dir = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, &doc.meta.project_id, &doc))
        .unwrap_or_else(|e| panic!("the project part does not apply: {e}. {REGENERATE}"));
    assert_eq!(
        db.get_search_profile().expect("profile"),
        doc.project.search_profile.clone().unwrap(),
        "{REGENERATE}"
    );
    let stored = db
        .with_lifecycle_tx(|tx| IrDb::get_realisations_in_conn(tx.conn()))
        .expect("realisations");
    assert_eq!(stored.len(), doc.project.realisation.len(), "{REGENERATE}");
}
