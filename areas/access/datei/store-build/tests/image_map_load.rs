//! Loading an image map and its tables through the file port: what an
//! accepted map stores, what a refused one names, and what a reload and an
//! apply do to it.

use datei_core_testing::ProjectBuilder;
use datei_store_build::files::{FileRole, LogicalPath, ProjectFiles};
use datei_store_build::ir::config_doc::{self, DroppedArtefact};
use datei_store_build::ir::image_map::{self, ImageMapError, KeyPart, Problem, Scope};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError};

const PROJECT_ID: &str = "demo-project";

fn path(p: &str) -> LogicalPath {
    LogicalPath::new(p).expect("a logical path")
}

/// A project of `map.toml` and the given tables.
fn project(map: &str, tables: &[(&str, FileRole, &str)]) -> ProjectFiles {
    let mut project = ProjectBuilder::new();
    project
        .insert(path("map.toml"), FileRole::ImageMap, map.as_bytes().to_vec())
        .expect("insert");
    for (p, role, text) in tables {
        project.insert(path(p), *role, text.as_bytes().to_vec()).expect("insert");
    }
    ProjectFiles::open(project.into_source()).expect("the project opens")
}

fn load(db: &mut IrDb, files: &ProjectFiles) -> Result<image_map::LoadReport, IrError> {
    db.with_lifecycle_tx(|tx| image_map::load(tx.conn(), files, "images", &path("map.toml")))
}

/// The problems of a refused load, as (file, line, problem).
fn refused(map: &str, tables: &[(&str, FileRole, &str)]) -> Vec<(String, usize, Problem)> {
    let mut db = IrDb::open_in_memory().expect("open");
    match load(&mut db, &project(map, tables)) {
        Err(IrError::ImageMap(errors)) => errors
            .0
            .into_iter()
            .map(|ImageMapError { file, line, problem }| (file, line, problem))
            .collect(),
        other => panic!("expected a refused image map, got {other:?}"),
    }
}

const TWO_HOSTS: &str = r#"[[source]]
name = "emanus"
kind = "iiif_image"
iiif_version = 2
template = "https://emanus.iiif.invalid/i3f/v20/{key}"
licence = "Public Domain Mark 1.0"
permalink = "https://emanus.iiif.invalid/view/{key}"

[[source]]
name = "ubbe"
kind = "iiif_image"
iiif_version = 3
template = "https://ubbe.iiif.invalid/image/v3.0/{value}"
table = "tables/ubbe.csv"
label = "UB Bern"

[[rule]]
name = "emanus-pages"
selector = "tei-pb[data-corresp]"
key = [{ attribute = "corresp", regex = "^emanus:(\\d+)$" }]
source = "emanus"
role = "facsimile"

[[rule]]
name = "ubbe-pages"
selector = "tei-pb"
key = [{ ancestor = "tei-div[data-type=\"ms\"]", attribute = "n" }, { text = "_" }, { xml_id = true }]
source = "ubbe"
role = "facsimile"
label = "Leaf"
fallback = "emanus-pages"

[[rule]]
name = "figures"
selector = "tei-figure[data-type=\"photo\"]"
key = [{ attribute = "facs" }]
source = "emanus"
role = "photo"
streams = []
"#;

const UBBE: &str = "key,value,label\nms_g001r,781bc15d,Recto\nms_g001r,99aa,Abklatsch\nms_g001v,22bb,\n";

fn two_hosts() -> ProjectFiles {
    project(TWO_HOSTS, &[("tables/ubbe.csv", FileRole::ImageTable, UBBE)])
}

#[test]
fn test_load_several_sources_with_different_hosts_stores_each() {
    let mut db = IrDb::open_in_memory().expect("open");
    let report = load(&mut db, &two_hosts()).expect("load");
    assert_eq!((report.sources, report.rules, report.table_rows), (2, 3, 3));
    let map = image_map::read(db.conn(), report.map_id).expect("read");
    let hosts: Vec<&str> = map.sources.iter().map(|s| s.template.host()).collect();
    assert_eq!(hosts, ["emanus.iiif.invalid", "ubbe.iiif.invalid"]);
    assert_eq!(map.sources[1].table, Some(path("tables/ubbe.csv")));
    assert_eq!(map.sources[1].label.as_deref(), Some("UB Bern"));
}

#[test]
fn test_load_keeps_every_key_part_in_order() {
    let mut db = IrDb::open_in_memory().expect("open");
    let report = load(&mut db, &two_hosts()).expect("load");
    let map = image_map::read(db.conn(), report.map_id).expect("read");
    assert_eq!(
        map.rules[1].key,
        vec![
            KeyPart::Ancestor {
                selector: "tei-div[data-type=\"ms\"]".into(),
                attribute: "n".into(),
                regex: None
            },
            KeyPart::Text("_".into()),
            KeyPart::XmlId { regex: None },
        ]
    );
    assert_eq!(map.rules[1].fallback.as_deref(), Some("emanus-pages"));
}

#[test]
fn test_load_selector_on_an_arbitrary_element_gets_element_scope() {
    let mut db = IrDb::open_in_memory().expect("open");
    let report = load(&mut db, &two_hosts()).expect("load");
    let map = image_map::read(db.conn(), report.map_id).expect("read");
    let figures = &map.rules[2];
    assert_eq!(figures.selector, "tei-figure[data-type=\"photo\"]");
    assert_eq!(figures.scope, Scope::Element);
    assert!(figures.streams.is_empty(), "an empty list is kept, not defaulted");
}

#[test]
fn test_load_fills_templates_with_the_key_and_with_the_table_value() {
    let mut db = IrDb::open_in_memory().expect("open");
    let report = load(&mut db, &two_hosts()).expect("load");
    let map = image_map::read(db.conn(), report.map_id).expect("read");
    let rows = image_map::table_rows(db.conn(), report.map_id).expect("rows");
    assert_eq!(
        map.sources[0].template.fill("1234", None),
        "https://emanus.iiif.invalid/i3f/v20/1234"
    );
    let row = &rows["ubbe"][1];
    assert_eq!((row.line, row.label.as_deref()), (3, Some("Abklatsch")));
    assert_eq!(
        map.sources[1].template.fill(&row.key, Some(&row.value)),
        "https://ubbe.iiif.invalid/image/v3.0/99aa"
    );
    assert_eq!(rows["ubbe"][2].label, None, "an empty label is no label");
}

#[test]
fn test_load_percent_encodes_a_key() {
    let mut db = IrDb::open_in_memory().expect("open");
    let report = load(&mut db, &two_hosts()).expect("load");
    let map = image_map::read(db.conn(), report.map_id).expect("read");
    assert_eq!(
        map.sources[0].permalink.as_ref().expect("a permalink").fill("Bl. 45v/ä", None),
        "https://emanus.iiif.invalid/view/Bl.%2045v%2F%C3%A4"
    );
}

const ONE_RULE: &str = r#"[[source]]
name = "s"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.invalid/iiif/3/{value}"
table = "t.csv"

[[rule]]
name = "pages"
selector = "tei-pb"
key = [{ xml_id = true }]
source = "s"
role = "facsimile"
"#;

fn with_table(csv: &str) -> Vec<(String, usize, Problem)> {
    refused(ONE_RULE, &[("t.csv", FileRole::ImageTable, csv)])
}

#[test]
fn test_load_unknown_key_is_refused_with_its_line() {
    let found = refused(
        &ONE_RULE.replace("role = \"facsimile\"", "role = \"facsimile\"\ncolour = \"red\""),
        &[],
    );
    assert_eq!(found.len(), 1);
    let (file, line, problem) = &found[0];
    assert_eq!((file.as_str(), *line), ("map.toml", 14));
    assert!(matches!(problem, Problem::Toml(m) if m.contains("colour")), "{problem:?}");
}

#[test]
fn test_load_malformed_csv_is_refused_at_the_record() {
    assert_eq!(
        with_table("key,value\ng001r,\"abc\ng001v,def\n"),
        [("t.csv".to_string(), 2, Problem::UnclosedQuote)]
    );
}

#[test]
fn test_load_wrong_table_header_is_refused() {
    assert_eq!(
        with_table("pb,uuid\ng001r,abc\n"),
        [("t.csv".to_string(), 1, Problem::Header("pb,uuid".into()))]
    );
}

#[test]
fn test_load_duplicate_key_and_value_names_both_lines() {
    assert_eq!(
        with_table("key,value\ng001r,abc\ng001v,def\ng001r,abc\n"),
        [(
            "t.csv".to_string(),
            4,
            Problem::DuplicateRow { key: "g001r".into(), value: "abc".into(), first_line: 2 }
        )]
    );
}

#[test]
fn test_load_table_missing_from_the_layout_is_refused() {
    assert_eq!(
        refused(ONE_RULE, &[]),
        [("map.toml".to_string(), 6, Problem::TableNotInLayout("t.csv".into()))]
    );
}

#[test]
fn test_load_table_of_another_role_is_refused() {
    assert_eq!(
        refused(ONE_RULE, &[("t.csv", FileRole::Edition, "key,value\n")]),
        [(
            "map.toml".to_string(),
            6,
            Problem::TableWrongRole { path: "t.csv".into(), role: "edition".into() }
        )]
    );
}

const SOURCE: &str = r#"[[source]]
name = "s"
kind = "iiif_image"
iiif_version = 2
template = "https://iiif.invalid/iiif/2/{key}"
"#;

/// A map of [`SOURCE`] and one rule `name` with `body`.
fn rule(name: &str, body: &str) -> String {
    format!(
        "\n[[rule]]\nname = \"{name}\"\nsource = \"s\"\nrole = \"facsimile\"\nkey = [{{ xml_id = true }}]\n{body}\n"
    )
}

fn problems_of(map: &str) -> Vec<(usize, Problem)> {
    refused(map, &[])
        .into_iter()
        .map(|(_, line, problem)| (line, problem))
        .collect()
}

#[test]
fn test_load_duplicate_source_name_is_refused() {
    let map = format!("{SOURCE}\n{SOURCE}");
    assert_eq!(
        problems_of(&map),
        [(8, Problem::DuplicateSource { name: "s".into(), first_line: 2 })]
    );
}

#[test]
fn test_load_fallback_cycle_is_refused_naming_the_rules() {
    let map = format!(
        "{SOURCE}{}{}{}",
        rule("a", "selector = \"tei-pb\"\nfallback = \"c\""),
        rule("b", "selector = \"tei-pb\"\nfallback = \"a\""),
        rule("c", "selector = \"tei-pb\"\nfallback = \"b\"")
    );
    let found = problems_of(&map);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0].1,
        Problem::FallbackCycle(vec!["a".into(), "c".into(), "b".into(), "a".into()])
    );
}

#[test]
fn test_load_fallback_to_a_missing_rule_is_refused() {
    let map = format!("{SOURCE}{}", rule("a", "selector = \"tei-pb\"\nfallback = \"nowhere\""));
    assert_eq!(problems_of(&map), [(13, Problem::FallbackMissing("nowhere".into()))]);
}

#[test]
fn test_load_regex_without_exactly_one_group_is_refused() {
    let map = format!(
        "{SOURCE}\n[[rule]]\nname = \"a\"\nsource = \"s\"\nrole = \"f\"\nselector = \"tei-pb\"\n\
         key = [{{ attribute = \"corresp\", regex = \"^emanus:\\\\d+$\" }}]\n"
    );
    assert_eq!(
        problems_of(&map),
        [(12, Problem::RegexGroups { regex: "^emanus:\\d+$".into(), groups: 0 })]
    );
}

#[test]
fn test_load_non_https_url_is_refused() {
    let map = SOURCE.replace("https://", "http://") + &rule("a", "selector = \"tei-pb\"");
    assert_eq!(problems_of(&map), [(5, Problem::NotHttps)]);
}

#[test]
fn test_load_url_whose_host_differs_from_its_template_is_refused() {
    let map = SOURCE.replace("https://iiif.invalid/iiif/2/{key}", "https://iiif.invalid{key}/iiif/2")
        + "permalink = \"https://{key}.invalid/view\"\n"
        + &rule("a", "selector = \"tei-pb\"");
    assert_eq!(problems_of(&map), [(5, Problem::HostNotFixed), (6, Problem::HostNotFixed)]);
}

#[test]
fn test_load_element_scope_on_an_empty_milestone_is_refused() {
    let map = format!("{SOURCE}{}", rule("a", "selector = \"tei-cb\"\nscope = \"element\""));
    assert_eq!(problems_of(&map), [(13, Problem::ElementScopeOnMilestone("cb".into()))]);
}

#[test]
fn test_load_refused_map_writes_nothing() {
    let mut db = IrDb::open_in_memory().expect("open");
    load(&mut db, &two_hosts()).expect("first load");
    let broken = project(
        &TWO_HOSTS.replace("iiif_version = 3", "iiif_version = 4"),
        &[("tables/ubbe.csv", FileRole::ImageTable, UBBE)],
    );
    assert!(load(&mut db, &broken).is_err());
    let maps = image_map::list(db.conn()).expect("list");
    assert_eq!(maps.len(), 1);
    assert_eq!(image_map::read(db.conn(), maps[0].id).expect("read").rules.len(), 3);
}

#[test]
fn test_reload_replaces_the_previous_rows() {
    let mut db = IrDb::open_in_memory().expect("open");
    load(&mut db, &two_hosts()).expect("first load");
    let second = project(ONE_RULE, &[("t.csv", FileRole::ImageTable, "key,value\ng001r,abc\n")]);
    let report = load(&mut db, &second).expect("reload");
    assert_eq!(image_map::list(db.conn()).expect("list").len(), 1);
    let count = |table: &str| -> i64 {
        db.conn()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .expect("count")
    };
    assert_eq!(
        (count("image_map_source"), count("image_map_rule"), count("image_map_table_row")),
        (1, 1, 1)
    );
    let rows = image_map::table_rows(db.conn(), report.map_id).expect("rows");
    assert_eq!(rows["s"][0].value, "abc");
}

#[test]
fn test_apply_config_drops_the_map_and_reports_it() {
    let mut db = IrDb::open_in_memory().expect("open");
    load(&mut db, &two_hosts()).expect("load");
    let hash = image_map::list(db.conn()).expect("list")[0].content_hash.clone();
    let exported = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .expect("export");
    assert_eq!(
        exported.project.image_maps[0].path,
        path("map.toml"),
        "the document names the map"
    );
    let dropped = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &exported))
        .expect("apply")
        .dropped;
    assert_eq!(
        dropped,
        [DroppedArtefact::ImageMap {
            name: "images".into(),
            original_path: "map.toml".into(),
            content_hash: hash
        }]
    );
    assert!(dropped[0].needs_loading());
    assert!(image_map::list(db.conn()).expect("list").is_empty());
}

#[test]
fn test_two_image_maps_of_one_name_are_refused_by_apply() {
    let mut db = IrDb::open_in_memory().expect("open");
    let mut doc = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .expect("export");
    let map = config_doc::ImageMapDoc { name: "images".into(), path: path("map.toml") };
    doc.project.image_maps = vec![map.clone(), map];
    let err = db
        .with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .unwrap_err();
    assert!(
        matches!(&err, IrError::InvalidConfig(m) if m.contains("two image maps share this name")),
        "{err:?}"
    );
}

#[test]
fn test_a_table_two_sources_share_is_read_once_and_bound_to_both() {
    let map = format!(
        "{}\n{}",
        ONE_RULE.split("[[rule]]").next().unwrap(),
        ONE_RULE
            .replace("name = \"s\"", "name = \"t\"")
            .replace("source = \"s\"", "source = \"t\"")
    );
    let found = refused(&map, &[("t.csv", FileRole::ImageTable, "key,value\na\n")]);
    assert_eq!(found, [("t.csv".to_string(), 2, Problem::FieldCount { found: 1, expected: 2 })]);
    let mut db = IrDb::open_in_memory().expect("open");
    let report = load(&mut db, &project(&map, &[("t.csv", FileRole::ImageTable, "key,value\na,b\n")])).expect("load");
    let rows = image_map::table_rows(db.conn(), report.map_id).expect("rows");
    assert_eq!((rows["s"].len(), rows["t"].len()), (1, 1));
}
