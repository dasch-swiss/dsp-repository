//! The configuration converter: which tokens of the four rewritten texts
//! change, which paths lose their directory name, what is left as
//! written, and what the whole-document contract (versions, refusals,
//! layout) is.

use datei_store_build::ir::config_doc::{
    self, ChunkDoc, ConfigDoc, ConfigEntryDoc, DtFilesDoc, DtTableDoc, EditedStyleDoc, FileBindingDoc, SplitEntryDoc,
    ViewDoc, CONFIG_FORMAT_VERSION,
};
use datei_store_build::ir::convert_config::{convert_config, Conversion, CreatedPlace, CreatedRealisation, Leftover};
use datei_store_build::ir::durable_id::file_token;
use datei_store_build::ir::registers::Register;
use datei_store_build::ir::schema::SCHEMA_VERSION;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError};
use datei_store_build::processing::realisation::tei_default_declaration;
use tempfile::TempDir;

const PROJECT_ID: &str = "demo-project";

fn view(styles: &[&str], config: &[(&str, &str)]) -> ViewDoc {
    ViewDoc {
        name: "reading".into(),
        label: "Reading".into(),
        driving_file: None,
        config: config
            .iter()
            .map(|(k, v)| ConfigEntryDoc { key: (*k).into(), value: (*v).into() })
            .collect(),
        split: vec![],
        files: vec![],
        edited_styles: styles
            .iter()
            .enumerate()
            .map(|(i, s)| EditedStyleDoc {
                element: "p".into(),
                selector: (*s).into(),
                order_idx: i as i64,
                css_body: "color: red".into(),
                label_generator: None,
            })
            .collect(),
        tables: vec![],
        bands: vec![],
        page_setup: None,
        chunks: vec![],
    }
}

/// A configuration document as text, stamped with `format` and `schema`.
fn doc_text(format: u32, schema: u32, views: Vec<ViewDoc>) -> String {
    doc_with(format, schema, |doc| doc.views = views)
}

/// An exported document changed by `edit`, as text stamped with `format`
/// and `schema`.
fn doc_with(format: u32, schema: u32, edit: impl FnOnce(&mut ConfigDoc)) -> String {
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).unwrap();
    let mut doc: ConfigDoc = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .unwrap();
    edit(&mut doc);
    let text = toml::to_string(&doc).unwrap();
    text.replace(
        &format!("schema_version = {SCHEMA_VERSION}"),
        &format!("schema_version = {schema}"),
    )
    .replace(
        &format!("config_format_version = {CONFIG_FORMAT_VERSION}"),
        &format!("config_format_version = {format}"),
    )
}

fn rewritten(text: &str) -> (String, usize, Vec<String>) {
    match convert_config(text, None).expect("convert") {
        Conversion::Rewritten { text, rewritten, leftovers, .. } => {
            (text, rewritten, leftovers.into_iter().map(|l| l.token).collect())
        }
        Conversion::Unchanged => panic!("expected a rewrite"),
    }
}

fn parse(text: &str) -> ConfigDoc {
    toml::from_str(text).expect("output parses")
}

/// Convert `input` as a selector; returns the output and the leftover tokens.
fn selector(input: &str) -> (String, Vec<String>) {
    let (text, _, leftovers) = rewritten(&doc_text(7, 63, vec![view(&[input], &[])]));
    (parse(&text).views[0].edited_styles[0].selector.clone(), leftovers)
}

fn column_css(input: &str) -> String {
    let (text, _, _) = rewritten(&doc_text(7, 63, vec![view(&[], &[("view.column_control_css", input)])]));
    parse(&text).views[0].config[0].value.clone()
}

#[test]
fn selectors_map() {
    let table = [
        ("cpe-ab[data-ana=\"gap\"]::before", "tei-ab[data-ana=\"gap\"]::before"),
        ("cpe-persname a.cpc-entity-link", "tei-persname a.datei-link-entity"),
        (".cpc-link-current", ".datei-link-current"),
        ("cpe-x-svg", "tei-x-svg"),
        ("cpe-l.cpe-no-rend", "tei-l.datei-no-rend"),
        ("cpe-note", "tei-note"),
        (":where(cpe-p, cpe-l) cpe-x-svg", ":where(tei-p, tei-l) tei-x-svg"),
        (".grid-slot-verses cpe-l", ".datei-slot-verses tei-l"),
        ("cpe-injected", "datei-label"),
        (".dt cpe-p", ".datei-table tei-p"),
        (".dt-row-header .dt-cell-1-2", ".datei-table-row-header .datei-table-cell-1-2"),
        (".grid-main-cell-r1-c2", ".datei-grid-cell-r1-c2"),
        ("cpe-p.grid-slot-margin", "tei-p.datei-slot-margin"),
        (".driven-band-note .driven-cell", ".datei-driven-band-note .datei-driven-cell"),
        (".driven-columns-button", ".datei-driven-columns-button"),
        ("mark.search-hit", "mark.datei-search-hit"),
    ];
    for (input, expected) in table {
        let (out, leftovers) = selector(input);
        assert_eq!(out, expected, "input {input}");
        assert!(leftovers.is_empty(), "input {input}: {leftovers:?}");
    }
}

#[test]
fn column_control_css_maps() {
    assert_eq!(column_css("width: var(--driven-col)"), "width: var(--datei-driven-col)");
    assert_eq!(
        column_css(".driven-columns { anchor-name: --driven-columns; }\n"),
        ".datei-driven-columns { anchor-name: --datei-driven-columns; }\n"
    );
}

#[test]
fn selectors_left_as_written() {
    // (input, leftover tokens reported)
    let table: [(&str, &[&str]); 12] = [
        ("[data-ana=\"cpe-x\"]", &[]),
        ("[data-rend='cpe-no-x']", &[]),
        ("/* cpe-p */ tei-p", &[]),
        (".my-cpe-x", &[]),
        ("--cpe-x", &["--cpe-x"]),
        ("cpe-", &["cpe-"]),
        ("datei-link", &[]),
        ("a[href*=\"www.tei-c.org\"]", &[]),
        ("CPE-P", &["CPE-P"]),
        ("driven", &[]),
        ("dt", &[]),
        ("a[data-x=\".driven-x\"]", &[]),
    ];
    for (input, leftovers) in table {
        let (out, found) = selector(input);
        assert_eq!(out, input, "input {input}");
        assert_eq!(found, leftovers, "input {input}");
    }
    let (out, _) = selector("www.tei-c.org");
    assert_eq!(out, "www.tei-c.org");
}

#[test]
fn whitespace_rules_and_references_are_rewritten_in_order() {
    let rules = r#"[{"after":"cpe-lb","unless_next":[{"selector":"cpe-pb.cpe-no-x"},{"selector":"cpe-pc"}]},{"after":"cpe-p"},{"after":"tei-l"}]"#;
    let refs = r#"[{"selector":"cpe-ref","entry":{"type":"pointer"},"link":{"type":"content"}},{"selector":".cpc-x cpe-rs","entry":{"type":"pointer"},"link":{"type":"content"}}]"#;
    let (text, n, _) = rewritten(&doc_text(
        7,
        64,
        vec![view(&[], &[("whitespace.rules", rules), ("links.references", refs)])],
    ));
    assert_eq!(n, 8);
    let doc = parse(&text);
    let r: serde_json::Value = serde_json::from_str(&doc.views[0].config[0].value).unwrap();
    assert_eq!(r[0]["after"], "tei-lb");
    assert_eq!(r[0]["unless_next"][0]["selector"], "tei-pb.datei-no-x");
    assert_eq!(r[0]["unless_next"][1]["selector"], "tei-pc");
    assert_eq!(r[1]["after"], "tei-p");
    assert_eq!(r[2]["after"], "tei-l");
    let f: serde_json::Value = serde_json::from_str(&doc.views[0].config[1].value).unwrap();
    assert_eq!(f[0]["selector"], "tei-ref");
    assert_eq!(f[1]["selector"], ".datei-x tei-rs");
}

#[test]
fn invalid_json_names_the_view_and_the_key() {
    let text = doc_text(7, 63, vec![view(&[], &[("whitespace.rules", "not json")])]);
    match convert_config(&text, None) {
        Err(IrError::ConfigConvertJson { view, key, .. }) => {
            assert_eq!(view, "reading");
            assert_eq!(key, "whitespace.rules");
        }
        other => panic!("got {other:?}"),
    }
    let text = doc_text(7, 63, vec![view(&[], &[("links.references", "{")])]);
    assert!(matches!(
        convert_config(&text, None),
        Err(IrError::ConfigConvertJson { key, .. }) if key == "links.references"
    ));
}

#[test]
fn format_7_at_schema_63_converts() {
    let (text, n, _) = rewritten(&doc_text(7, 63, vec![view(&["cpe-p"], &[])]));
    assert_eq!(n, 1);
    let doc = parse(&text);
    assert_eq!(doc.meta.schema_version, SCHEMA_VERSION);
    assert_eq!(doc.meta.config_format_version, CONFIG_FORMAT_VERSION);
}

#[test]
fn format_7_at_schema_64_converts() {
    rewritten(&doc_text(7, 64, vec![view(&["cpe-p"], &[])]));
}

#[test]
fn format_6_at_schema_63_converts() {
    rewritten(&doc_text(6, 63, vec![view(&["cpe-p"], &[])]));
}

#[test]
fn the_output_passes_ensure_compatible_and_apply_config() {
    let (text, _, _) = rewritten(&doc_text(
        7,
        63,
        vec![view(
            &["cpe-ab", ".dt cpe-p"],
            &[
                ("view.display_unit_kind", "file_based"),
                ("view.chunking", "none"),
                ("whitespace.rules", r#"[{"after":"cpe-lb"}]"#),
            ],
        )],
    ));
    let doc = parse(&text);
    doc.meta.ensure_compatible(PROJECT_ID).unwrap();
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).unwrap();
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
}

#[test]
fn converting_the_output_again_is_unchanged() {
    let (text, _, _) = rewritten(&doc_text(7, 63, vec![view(&["cpe-p"], &[])]));
    assert_eq!(convert_config(&text, None).unwrap(), Conversion::Unchanged);
}

#[test]
fn an_older_schema_is_refused() {
    let text = doc_text(7, 40, vec![view(&["cpe-p"], &[])]);
    assert!(matches!(
        convert_config(&text, None),
        Err(IrError::ConfigConvertUnsupported { found_format: 7, found_schema: 40 })
    ));
}

#[test]
fn a_newer_format_is_refused() {
    let newer = CONFIG_FORMAT_VERSION + 1;
    let text = doc_text(newer, SCHEMA_VERSION, vec![]);
    assert!(matches!(
        convert_config(&text, None),
        Err(IrError::ConfigConvertTooNew {
            found_format,
            current_format: CONFIG_FORMAT_VERSION
        }) if found_format == newer
    ));
}

#[test]
fn header_comment_key_order_and_quoting_survive() {
    let base = doc_text(7, 63, vec![view(&["cpe-p"], &[])]);
    let input = format!("# header comment\n{base}").replace("selector = \"cpe-p\"", "selector = 'cpe-p' # keep me");
    assert!(input.contains("selector = 'cpe-p' # keep me"));
    let (out, _, _) = rewritten(&input);
    assert!(out.starts_with("# header comment\n"));
    assert!(out.contains("selector = 'tei-p' # keep me"), "{out}");
    let keys = |t: &str| {
        t.lines()
            .map(|l| l.split(" = ").next().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&input), keys(&out));
}

#[test]
fn more_selector_names_map() {
    let table = [
        ("tei-p:has(var(--driven-col))", "tei-p:has(var(--datei-driven-col))"),
        (
            "tei-p:has(var(--tei-person-color))",
            "tei-p:has(var(--datei-theme-person-color))",
        ),
        (".hi-match", ".datei-highlight"),
        (".grid-main > cpe-p", ".datei-grid > tei-p"),
        ("mark.search-hit-approximate", "mark.datei-search-hit-approximate"),
    ];
    for (input, expected) in table {
        let (out, leftovers) = selector(input);
        assert_eq!(out, expected, "input {input}");
        assert!(leftovers.is_empty(), "input {input}: {leftovers:?}");
    }
}

#[test]
fn a_bare_prefix_is_a_leftover_and_is_not_rewritten() {
    for input in ["cpe-no-", "cpe-x-", "cpe-behaviour-", "--tei-", "grid-slot-"] {
        let class = if input.starts_with("grid") {
            ".grid-slot-"
        } else {
            input
        };
        let (out, found) = selector(class);
        assert_eq!(out, class, "input {class}");
        assert_eq!(found, [class.trim_start_matches('.')], "input {class}");
    }
}

#[test]
fn column_control_css_renames_theme_variables() {
    assert_eq!(
        column_css("color: var(--tei-person-color)"),
        "color: var(--datei-theme-person-color)"
    );
}

#[test]
fn css_body_gets_custom_property_renames_only() {
    let mut v = view(&["cpe-p"], &[]);
    v.edited_styles[0].css_body = ".dt { width: var(--driven-columns); color: var(--tei-link-color); }".into();
    let (text, n, leftovers) = rewritten(&doc_text(7, 63, vec![v]));
    assert_eq!(n, 3);
    assert_eq!(
        parse(&text).views[0].edited_styles[0].css_body,
        ".dt { width: var(--datei-driven-columns); color: var(--datei-theme-link-color); }"
    );
    assert_eq!(leftovers, ["dt"]);
}

#[test]
fn unknown_json_fields_survive() {
    let rules = r#"[{"look_past":["a"],"after":"cpe-p","extra":{"k":1},"unless_next":[{"text":"x","selector":"cpe-q","zz":true}]}]"#;
    let refs = r#"[{"extra":[1,2],"selector":"cpe-ref","entry":{"type":"pointer"}}]"#;
    let (text, n, _) = rewritten(&doc_text(
        7,
        64,
        vec![view(&[], &[("whitespace.rules", rules), ("links.references", refs)])],
    ));
    assert_eq!(n, 3);
    let doc = parse(&text);
    let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
    assert_eq!(
        json(&doc.views[0].config[0].value),
        json(
            r#"[{"look_past":["a"],"after":"tei-p","extra":{"k":1},"unless_next":[{"text":"x","selector":"tei-q","zz":true}]}]"#
        )
    );
    assert_eq!(
        json(&doc.views[0].config[1].value),
        json(r#"[{"extra":[1,2],"selector":"tei-ref","entry":{"type":"pointer"}}]"#)
    );
}

#[test]
fn an_unquoted_url_is_left_as_written() {
    assert_eq!(
        column_css(".x{background:url(img/cpe-logo.png)} .dt{}"),
        ".x{background:url(img/cpe-logo.png)} .datei-table{}"
    );
}

#[test]
fn a_reserved_table_name_is_refused_naming_the_view_and_the_table() {
    let mut v = view(&["cpe-p"], &[]);
    v.tables = vec![DtTableDoc {
        name: "row-header".into(),
        containment_path: None,
        files: None,
        restrict_to_current_chunk: true,
        condition: "true".into(),
        style_json: None,
        rows: vec![],
    }];
    match convert_config(&doc_text(7, 63, vec![v]), None) {
        Err(IrError::ConfigConvertTableName { view, table, .. }) => {
            assert_eq!(view, "reading");
            assert_eq!(table, "row-header");
        }
        other => panic!("got {other:?}"),
    }
}

#[test]
fn a_leftover_in_an_unknown_field_is_reported_in_class_position() {
    let mut v = view(&["cpe-p"], &[]);
    v.edited_styles[0].css_body = "color: red".into();
    v.label = ".dt-x and cpe-y".into();
    let (_, _, leftovers) = rewritten(&doc_text(7, 63, vec![v]));
    assert_eq!(leftovers, ["dt-x", "cpe-y"]);
}

#[test]
fn a_freshly_built_current_document_is_unchanged() {
    let text = doc_text(CONFIG_FORMAT_VERSION, SCHEMA_VERSION, vec![view(&["tei-p"], &[])]);
    assert_eq!(convert_config(&text, None).unwrap(), Conversion::Unchanged);
}

#[test]
fn the_current_format_at_another_schema_is_refused() {
    let text = doc_text(CONFIG_FORMAT_VERSION, 64, vec![view(&["tei-p"], &[])]);
    assert!(matches!(
        convert_config(&text, None),
        Err(IrError::ConfigConvertUnsupported { found_format: CONFIG_FORMAT_VERSION, found_schema: 64 })
    ));
}

#[test]
fn every_toml_string_form_converts_to_the_same_value() {
    let base = doc_text(7, 63, vec![view(&["cpe-p"], &[])]);
    let forms = [
        (r#"selector = "cpe-p""#, "tei-p"),
        (r#"selector = """cpe-p""""#, "tei-p"),
        ("selector = '''cpe-p'''", "tei-p"),
        (r#"selector = "cpe-p [x=\"y\"]\t""#, "tei-p [x=\"y\"]\t"),
        (r#"selector = 'cpe-p [x="y"]'"#, "tei-p [x=\"y\"]"),
    ];
    for (raw, expected) in forms {
        let input = base.replace(r#"selector = "cpe-p""#, raw);
        assert!(input.contains(raw), "{raw}");
        let (out, _, _) = rewritten(&input);
        assert_eq!(parse(&out).views[0].edited_styles[0].selector, expected, "{raw}");
    }
}

// ===== Paths ===========================================================

/// The converted document, the directory name stripped and the leftovers.
fn converted(text: &str, strip_prefix: Option<&str>) -> (ConfigDoc, Option<String>, Vec<Leftover>) {
    match convert_config(text, strip_prefix).expect("convert") {
        Conversion::Rewritten { text, stripped, leftovers, .. } => (parse(&text), stripped, leftovers),
        Conversion::Unchanged => panic!("expected a rewrite"),
    }
}

/// A view binding `paths`, in order.
fn view_of(paths: &[&str]) -> ViewDoc {
    let mut v = view(&[], &[]);
    v.files = paths
        .iter()
        .enumerate()
        .map(|(i, p)| FileBindingDoc {
            original_path: (*p).into(),
            kind: "tei".into(),
            sort_index: i as i32,
        })
        .collect();
    v
}

fn table(name: &str, files: Option<DtFilesDoc>, condition: &str) -> DtTableDoc {
    DtTableDoc {
        name: name.into(),
        containment_path: None,
        files,
        restrict_to_current_chunk: true,
        condition: condition.into(),
        style_json: None,
        rows: vec![],
    }
}

fn chunk(path: &str, durable_id: &str) -> ChunkDoc {
    ChunkDoc {
        original_path: path.into(),
        durable_id: durable_id.into(),
        order_index: 0,
        label: None,
    }
}

fn register(file: &str) -> Register {
    Register { file: file.into(), view: "reading".into(), copies: vec![] }
}

#[test]
fn file_bindings_are_rewritten() {
    let text = doc_text(8, 65, vec![view_of(&["bibles/1553.xml", "bibles/1726.xml"])]);
    let (doc, stripped, _) = converted(&text, None);
    assert_eq!(stripped.as_deref(), Some("bibles"));
    let paths: Vec<_> = doc.views[0].files.iter().map(|f| &f.original_path).collect();
    assert_eq!(paths, ["1553.xml", "1726.xml"]);
    assert_eq!(doc.meta.config_format_version, CONFIG_FORMAT_VERSION);
    assert_eq!(doc.meta.schema_version, SCHEMA_VERSION);
}

#[test]
fn split_entries_are_rewritten() {
    let mut v = view(&[], &[]);
    v.split = vec![SplitEntryDoc {
        original_path: "bibles/1553.xml".into(),
        field: "boundary".into(),
        value: "div".into(),
    }];
    let (doc, _, _) = converted(&doc_text(8, 65, vec![v]), None);
    assert_eq!(doc.views[0].split[0].original_path, "1553.xml");
}

#[test]
fn chunk_paths_are_rewritten() {
    let mut v = view(&[], &[]);
    v.chunks = vec![chunk("bibles/1553.xml", "aaaaaaaaaaaa~3")];
    let (doc, _, _) = converted(&doc_text(8, 65, vec![v]), None);
    assert_eq!(doc.views[0].chunks[0].original_path, "1553.xml");
}

#[test]
fn table_file_subsets_are_rewritten() {
    let mut v = view(&[], &[]);
    v.tables = vec![table(
        "verses",
        Some(DtFilesDoc::Paths {
            paths: vec!["bibles/1553.xml".into(), "bibles/1726.xml".into()],
        }),
        "true",
    )];
    let (doc, _, _) = converted(&doc_text(8, 65, vec![v]), None);
    assert_eq!(
        doc.views[0].tables[0].files,
        Some(DtFilesDoc::Paths { paths: vec!["1553.xml".into(), "1726.xml".into()] })
    );
}

#[test]
fn register_files_are_rewritten() {
    let text = doc_with(8, 65, |doc| {
        doc.project.registers = vec![register("reg/persons.xml")];
    });
    let (doc, stripped, _) = converted(&text, None);
    assert_eq!(stripped.as_deref(), Some("reg"));
    assert_eq!(doc.project.registers[0].file, "persons.xml");
}

/// The text of `doc_text(12, 69, …)` with an index declaration and the
/// project's header entries `header` appended.
fn with_index_declarations(header: &str) -> String {
    let mut text = doc_text(
        12,
        69,
        vec![view(
            &[],
            &[("occurrences.index", "personen"), ("view.heading", "Personen")],
        )],
    );
    text.push_str(
        "\n[[project.indexes]]\nid = \"personen\"\nname = \"Personen\"\nslug = \"personen\"\n\
         register = \"persons.xml\"\n",
    );
    text.push_str(header);
    text
}

fn converted_doc(text: &str) -> ConfigDoc {
    match convert_config(text, Some("")).expect("convert") {
        Conversion::Rewritten { text: out, .. } => parse(&out),
        Conversion::Unchanged => panic!("expected a rewrite"),
    }
}

#[test]
fn index_page_keys_are_dropped() {
    let doc = converted_doc(&with_index_declarations(
        "\n[[project.header]]\nsearch = true\n\n[[project.header]]\nindex = \"personen\"\n",
    ));
    assert_eq!(doc.meta.config_format_version, CONFIG_FORMAT_VERSION);
    assert_eq!(doc.project.header.len(), 1);
    assert!(doc.project.header[0].search);
    let keys: Vec<&str> = doc.views[0].config.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(keys, ["view.heading"]);
}

#[test]
fn a_format_13_document_loses_its_index_page_keys() {
    let text = with_index_declarations("\n[[project.header]]\nindex = \"personen\"\n")
        .replace("schema_version = 69", "schema_version = 70")
        .replace("config_format_version = 12", "config_format_version = 13");
    let doc = converted_doc(&text);
    assert!(doc.project.header.is_empty());
    let keys: Vec<&str> = doc.views[0].config.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(keys, ["view.heading"]);
}

#[test]
fn an_inline_header_loses_its_index_entries() {
    let text = with_index_declarations("").replacen(
        "[project]\n",
        "[project]\nheader = [{ index = \"personen\" }, { search = true }]\n",
        1,
    );
    let doc = converted_doc(&text);
    assert_eq!(doc.project.header.len(), 1);
    assert!(doc.project.header[0].search);
}

#[test]
fn a_header_of_index_entries_only_becomes_the_default_header() {
    let doc = converted_doc(&with_index_declarations("\n[[project.header]]\nindex = \"personen\"\n"));
    assert!(doc.project.header.is_empty());
}

#[test]
fn a_current_document_declaring_an_index_page_is_refused() {
    let text = with_index_declarations("")
        .replace("schema_version = 69", &format!("schema_version = {SCHEMA_VERSION}"))
        .replace(
            "config_format_version = 12",
            &format!("config_format_version = {CONFIG_FORMAT_VERSION}"),
        );
    assert!(ConfigDoc::parse(&text).is_err());
}

#[test]
fn a_table_over_all_files_is_left_as_it_is() {
    let mut v = view_of(&["bibles/1553.xml"]);
    v.tables = vec![table("verses", Some(DtFilesDoc::All { all: true }), "true")];
    let (doc, _, _) = converted(&doc_text(8, 65, vec![v]), None);
    assert_eq!(doc.views[0].tables[0].files, Some(DtFilesDoc::All { all: true }));
}

#[test]
fn a_chunk_id_gets_the_token_of_its_new_path_and_keeps_its_body() {
    let mut v = view(&[], &[]);
    let old = format!("{}~div-3", file_token("bibles/1553.xml"));
    v.chunks = vec![chunk("bibles/1553.xml", &old)];
    let (doc, _, _) = converted(&doc_text(8, 65, vec![v]), None);
    assert_eq!(doc.views[0].chunks[0].durable_id, format!("{}~div-3", file_token("1553.xml")));
}

#[test]
fn a_chunk_id_without_a_separator_is_refused_naming_the_chunk() {
    let mut v = view(&[], &[]);
    v.chunks = vec![chunk("bibles/1553.xml", "no-separator")];
    match convert_config(&doc_text(8, 65, vec![v]), None) {
        Err(IrError::ConfigConvertChunkId { view, chunk }) => {
            assert_eq!(view, "reading");
            assert_eq!(chunk, "no-separator");
        }
        other => panic!("got {other:?}"),
    }
}

#[test]
fn mixed_paths_are_refused_naming_them() {
    for files in [["1553.xml", "bibles/1726.xml"], ["bibles/1553.xml", "psalms/1726.xml"]] {
        let text = doc_text(8, 65, vec![view_of(&files)]);
        match convert_config(&text, None) {
            Err(IrError::ConfigConvertMixedPaths { paths }) => assert_eq!(paths, files),
            other => panic!("got {other:?}"),
        }
    }
}

#[test]
fn with_a_strip_prefix_mixed_paths_convert() {
    let text = doc_text(8, 65, vec![view_of(&["1553.xml", "bibles/1726.xml"])]);
    let (doc, stripped, _) = converted(&text, Some(""));
    assert_eq!(stripped, None);
    let paths: Vec<_> = doc.views[0].files.iter().map(|f| &f.original_path).collect();
    assert_eq!(paths, ["1553.xml", "bibles/1726.xml"]);
    assert_eq!(doc.meta.config_format_version, CONFIG_FORMAT_VERSION);
}

#[test]
fn a_given_strip_prefix_drops_that_segment() {
    let text = doc_text(8, 65, vec![view_of(&["ed/a/1553.xml", "ed/b/1726.xml"])]);
    let (doc, stripped, _) = converted(&text, Some("ed"));
    assert_eq!(stripped.as_deref(), Some("ed"));
    let paths: Vec<_> = doc.views[0].files.iter().map(|f| &f.original_path).collect();
    assert_eq!(paths, ["a/1553.xml", "b/1726.xml"]);
}

#[test]
fn a_strip_prefix_a_path_lacks_is_refused() {
    let text = doc_text(8, 65, vec![view_of(&["bibles/1553.xml", "1726.xml"])]);
    match convert_config(&text, Some("bibles")) {
        Err(IrError::ConfigConvertPrefixMissing { prefix, paths }) => {
            assert_eq!(prefix, "bibles");
            assert_eq!(paths, ["1726.xml"]);
        }
        other => panic!("got {other:?}"),
    }
}

#[test]
fn loose_one_segment_paths_convert_with_nothing_stripped() {
    let text = doc_text(8, 65, vec![view_of(&["1553.xml", "1726.xml"])]);
    let (doc, stripped, _) = converted(&text, None);
    assert_eq!(stripped, None);
    let paths: Vec<_> = doc.views[0].files.iter().map(|f| &f.original_path).collect();
    assert_eq!(paths, ["1553.xml", "1726.xml"]);
    assert_eq!(doc.meta.config_format_version, CONFIG_FORMAT_VERSION);
    assert_eq!(doc.meta.schema_version, SCHEMA_VERSION);
}

#[test]
fn a_document_without_paths_converts_with_nothing_stripped() {
    let (doc, stripped, _) = converted(&doc_text(8, 65, vec![view(&[], &[])]), None);
    assert_eq!(stripped, None);
    assert_eq!(doc.meta.config_format_version, CONFIG_FORMAT_VERSION);
    assert_eq!(doc.meta.schema_version, SCHEMA_VERSION);
}

#[test]
fn a_condition_holding_the_stripped_name_is_a_leftover() {
    let mut v = view_of(&["bibles/1553.xml", "bibles/1726.xml"]);
    let condition = r#"file.name == "bibles/1553.xml""#;
    v.tables = vec![table("verses", None, condition)];
    let (_, _, leftovers) = converted(&doc_text(8, 65, vec![v]), None);
    assert_eq!(
        leftovers,
        [Leftover {
            location: "views[reading].tables[verses].condition".into(),
            token: condition.into(),
        }]
    );
}

#[test]
fn a_format_7_document_converts_to_the_current_format_with_logical_paths_in_one_call() {
    let mut v = view_of(&["bibles/1553.xml", "bibles/1726.xml"]);
    v.edited_styles = view(&["cpe-p"], &[]).edited_styles;
    let (doc, stripped, _) = converted(&doc_text(7, 64, vec![v]), None);
    assert_eq!(stripped.as_deref(), Some("bibles"));
    assert_eq!(doc.views[0].edited_styles[0].selector, "tei-p");
    assert_eq!(doc.views[0].files[0].original_path, "1553.xml");
    assert_eq!(doc.meta.config_format_version, CONFIG_FORMAT_VERSION);
    assert_eq!(doc.meta.schema_version, SCHEMA_VERSION);
}

#[test]
fn format_11_at_schema_66_with_a_current_whitespace_configuration_is_only_stamped() {
    let text = doc_text(11, 66, vec![view_of(&["bibles/1553.xml", "bibles/1726.xml"])]);
    match convert_config(&text, None).unwrap() {
        Conversion::Rewritten { text: out, rewritten, stripped_paths, .. } => {
            assert_eq!(
                out,
                text.replace("schema_version = 66", &format!("schema_version = {SCHEMA_VERSION}"))
                    .replace(
                        "config_format_version = 11",
                        &format!("config_format_version = {CONFIG_FORMAT_VERSION}")
                    )
            );
            assert_eq!(rewritten, 0);
            assert_eq!(stripped_paths, 0);
        }
        other => panic!("got {other:?}"),
    }
}

#[test]
fn a_format_11_whitespace_configuration_becomes_honouring_xml_space() {
    let text = doc_text(11, 67, vec![view_of(&["a.xml"])]).replace(
        "[project.whitespace_config]\nhonour_xml_space = true\n",
        "[project.whitespace_config]\nmode = \"preserve_inter_element\"\n",
    );
    assert!(text.contains("mode = \"preserve_inter_element\""), "{text}");
    match convert_config(&text, None).unwrap() {
        Conversion::Rewritten { text: out, .. } => {
            assert_eq!(
                out,
                text.replace(
                    "config_format_version = 11",
                    &format!("config_format_version = {CONFIG_FORMAT_VERSION}")
                )
                .replace("schema_version = 67", &format!("schema_version = {SCHEMA_VERSION}"))
                .replace("mode = \"preserve_inter_element\"", "honour_xml_space = true")
            );
            assert!(parse(&out).project.whitespace_config.honour_xml_space);
        }
        other => panic!("got {other:?}"),
    }
}

const OBJECT_RULES: &str =
    r#"[{"after":"tei-w","unless_next":{"selector":"tei-pc","text":"^x"},"look_past":["a"]},{"after":"tei-pc"}]"#;
const LIST_RULES: &str =
    r#"[{"after":"tei-w","unless_next":[{"selector":"tei-pc","text":"^x"}],"look_past":["a"]},{"after":"tei-pc"}]"#;

fn rules_of(text: &str) -> serde_json::Value {
    let doc = parse(text);
    serde_json::from_str(&doc.views[0].config[0].value).unwrap()
}

#[test]
fn an_unless_next_object_becomes_a_list_of_one_condition_at_every_older_format() {
    for (format, schema) in [(6, 63), (7, 64), (8, 65), (9, 66), (10, 66)] {
        let (text, n, _) = rewritten(&doc_text(
            format,
            schema,
            vec![view(&[], &[("whitespace.rules", OBJECT_RULES)])],
        ));
        assert_eq!(n, 0, "format {format}");
        assert_eq!(
            rules_of(&text),
            serde_json::from_str::<serde_json::Value>(LIST_RULES).unwrap(),
            "format {format}"
        );
    }
}

#[test]
fn an_unless_next_object_is_wrapped_in_every_view() {
    let mut second = view(&[], &[("whitespace.rules", OBJECT_RULES)]);
    second.name = "other".into();
    second.label = "Other".into();
    let (text, _, _) = rewritten(&doc_text(
        10,
        66,
        vec![view(&[], &[("whitespace.rules", OBJECT_RULES)]), second],
    ));
    let expected = serde_json::from_str::<serde_json::Value>(LIST_RULES).unwrap();
    let doc = parse(&text);
    for v in &doc.views {
        let rules: serde_json::Value = serde_json::from_str(&v.config[0].value).unwrap();
        assert_eq!(rules, expected, "view {}", v.name);
    }
}

#[test]
fn invalid_whitespace_rules_json_at_format_10_is_a_json_error() {
    let text = doc_text(10, 66, vec![view(&[], &[("whitespace.rules", "not json")])]);
    match convert_config(&text, None) {
        Err(IrError::ConfigConvertJson { key, .. }) => assert_eq!(key, "whitespace.rules"),
        other => panic!("expected ConfigConvertJson, got {other:?}"),
    }
}

#[test]
fn an_unless_next_list_passes_unchanged() {
    let (text, _, _) = rewritten(&doc_text(10, 66, vec![view(&[], &[("whitespace.rules", LIST_RULES)])]));
    assert_eq!(rules_of(&text), serde_json::from_str::<serde_json::Value>(LIST_RULES).unwrap());
}

#[test]
fn the_selector_rewrite_reaches_every_condition_of_a_list() {
    let rules =
        r#"[{"after":"cpe-w","unless_next":[{"selector":"cpe-pc"},{"text":"x"},{"selector":"cpe-pb.cpe-no-x"}]}]"#;
    let (text, n, leftovers) = rewritten(&doc_text(7, 64, vec![view(&[], &[("whitespace.rules", rules)])]));
    assert_eq!(n, 4);
    assert!(leftovers.is_empty());
    let r = rules_of(&text);
    assert_eq!(r[0]["after"], "tei-w");
    assert_eq!(r[0]["unless_next"][0]["selector"], "tei-pc");
    assert_eq!(r[0]["unless_next"][2]["selector"], "tei-pb.datei-no-x");
}

#[test]
fn a_format_9_document_is_only_stamped_and_keeps_a_shared_leading_folder() {
    let mut v = view_of(&["Briefe/a.xml", "Briefe/b.xml"]);
    v.chunks = vec![chunk("Briefe/a.xml", "aaaaaaaaaaaa~3")];
    let text = doc_text(9, 66, vec![v]);
    match convert_config(&text, None).unwrap() {
        Conversion::Rewritten {
            text: out, rewritten, stripped, stripped_paths, leftovers, ..
        } => {
            assert_eq!(
                out,
                text.replace(
                    "config_format_version = 9",
                    &format!("config_format_version = {CONFIG_FORMAT_VERSION}")
                )
                .replace("schema_version = 66", &format!("schema_version = {SCHEMA_VERSION}"))
            );
            assert_eq!(rewritten, 0);
            assert_eq!(stripped, None);
            assert_eq!(stripped_paths, 0);
            assert!(leftovers.is_empty());
        }
        other => panic!("got {other:?}"),
    }
}

#[test]
fn absolute_paths_are_not_stripped_and_are_refused_naming_them() {
    let text = doc_text(8, 65, vec![view_of(&["/data/a.xml", "/data/b.xml"])]);
    match convert_config(&text, None) {
        Err(IrError::ConfigConvertPath { location, source }) => {
            assert_eq!(location, "views[reading].files[0].original_path");
            assert!(
                matches!(&source, datei_store_build::files::LayoutError::BadPath { path, .. } if path == "/data/a.xml"),
                "{source:?}"
            );
        }
        other => panic!("got {other:?}"),
    }
}

#[test]
fn absolute_and_relative_paths_are_refused_as_mixed() {
    let files = ["/data/a.xml", "bibles/b.xml"];
    let text = doc_text(8, 65, vec![view_of(&files)]);
    match convert_config(&text, None) {
        Err(IrError::ConfigConvertMixedPaths { paths }) => assert_eq!(paths, files),
        other => panic!("got {other:?}"),
    }
}

#[test]
fn an_output_path_that_is_not_logical_is_refused_naming_it() {
    // (input path, strip prefix, the output path refused)
    for (given, strip, want) in [
        ("bibles//a.xml", None, "/a.xml"),
        ("bibles/../x.xml", None, "../x.xml"),
        ("bibles/./a.xml", None, "./a.xml"),
        ("bibles/", Some(""), "bibles/"),
        ("bibles\\a.xml", Some(""), "bibles\\a.xml"),
    ] {
        let text = doc_text(8, 65, vec![view_of(&["bibles/ok.xml", given])]);
        match convert_config(&text, strip) {
            Err(IrError::ConfigConvertPath { location, source }) => {
                assert_eq!(location, "views[reading].files[1].original_path", "{given:?}");
                assert!(
                    matches!(&source, datei_store_build::files::LayoutError::BadPath { path, .. } if path == want),
                    "{given:?}: {source:?}"
                );
            }
            other => panic!("{given:?}: got {other:?}"),
        }
    }
}

#[test]
fn a_name_ending_in_the_stripped_name_is_not_a_leftover() {
    let mut v = view_of(&["bibles/1553.xml", "bibles/1726.xml"]);
    let kept = r#"file.name == "notbibles/x""#;
    let reported = r#"file.name == "bibles/1553.xml""#;
    v.tables = vec![table("kept", None, kept), table("reported", None, reported)];
    let (_, _, leftovers) = converted(&doc_text(8, 65, vec![v]), None);
    assert_eq!(
        leftovers,
        [Leftover {
            location: "views[reading].tables[reported].condition".into(),
            token: reported.into(),
        }]
    );
}

#[test]
fn format_12_at_schema_67_is_only_stamped() {
    let text = doc_text(12, 67, vec![view_of(&["a.xml"])]);
    match convert_config(&text, None).unwrap() {
        Conversion::Rewritten { text: out, .. } => assert_eq!(
            out,
            text.replace("schema_version = 67", &format!("schema_version = {SCHEMA_VERSION}"))
                .replace(
                    "config_format_version = 12",
                    &format!("config_format_version = {CONFIG_FORMAT_VERSION}")
                )
        ),
        other => panic!("got {other:?}"),
    }
}

#[test]
fn format_12_at_schema_69_is_only_stamped() {
    let text = doc_text(12, 69, vec![view_of(&["a.xml"])]);
    match convert_config(&text, None).unwrap() {
        Conversion::Rewritten { text: out, .. } => assert_eq!(
            out,
            text.replace("schema_version = 69", &format!("schema_version = {SCHEMA_VERSION}"))
                .replace(
                    "config_format_version = 12",
                    &format!("config_format_version = {CONFIG_FORMAT_VERSION}")
                )
        ),
        other => panic!("got {other:?}"),
    }
}

#[test]
fn format_13_at_schema_70_is_only_stamped_and_then_applies() {
    let text = doc_text(
        13,
        70,
        vec![view(
            &["tei-p"],
            &[("view.display_unit_kind", "file_based"), ("view.chunking", "none")],
        )],
    );
    let out = match convert_config(&text, None).unwrap() {
        Conversion::Rewritten { text: out, .. } => out,
        other => panic!("got {other:?}"),
    };
    assert_eq!(
        out,
        text.replace("schema_version = 70", &format!("schema_version = {SCHEMA_VERSION}"))
            .replace(
                "config_format_version = 13",
                &format!("config_format_version = {CONFIG_FORMAT_VERSION}")
            )
    );
    let doc = parse(&out);
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).unwrap();
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
}

#[test]
fn format_14_at_schema_70_is_only_stamped_and_then_applies() {
    let text = doc_text(
        14,
        70,
        vec![view(
            &["tei-p"],
            &[("view.display_unit_kind", "file_based"), ("view.chunking", "none")],
        )],
    );
    let out = match convert_config(&text, None).unwrap() {
        Conversion::Rewritten { text: out, .. } => out,
        other => panic!("got {other:?}"),
    };
    assert_eq!(
        out,
        text.replace("schema_version = 70", &format!("schema_version = {SCHEMA_VERSION}"))
            .replace(
                "config_format_version = 14",
                &format!("config_format_version = {CONFIG_FORMAT_VERSION}")
            )
    );
    let doc = parse(&out);
    assert_eq!(doc.meta.config_format_version, CONFIG_FORMAT_VERSION);
    assert_eq!(doc.meta.schema_version, SCHEMA_VERSION);
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).unwrap();
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
}

#[test]
fn format_12_at_schema_68_is_only_stamped() {
    let text = doc_text(12, 68, vec![view_of(&["a.xml"])]);
    match convert_config(&text, None).unwrap() {
        Conversion::Rewritten { text: out, .. } => assert_eq!(
            out,
            text.replace("schema_version = 68", &format!("schema_version = {SCHEMA_VERSION}"))
                .replace(
                    "config_format_version = 12",
                    &format!("config_format_version = {CONFIG_FORMAT_VERSION}")
                )
        ),
        other => panic!("got {other:?}"),
    }
}

const RULES: &str = r#"[{"element":"w","attribute":"norm"},{"element":"pc","attribute":"xml:norm"}]"#;

fn converted_realisations(text: &str) -> (ConfigDoc, Vec<CreatedRealisation>) {
    match convert_config(text, None).expect("convert") {
        Conversion::Rewritten { text, realisations, .. } => (parse(&text), realisations),
        Conversion::Unchanged => panic!("expected a rewrite"),
    }
}

fn view_named(name: &str, config: &[(&str, &str)]) -> ViewDoc {
    ViewDoc { name: name.into(), ..view(&[], config) }
}

#[test]
fn test_convert_text_from_attribute_becomes_realisations_and_view_settings() {
    let text = doc_text(14, 70, vec![view(&[], &[("text.from_attribute", RULES)])]);
    let (doc, created) = converted_realisations(&text);
    assert_eq!(
        created,
        [
            CreatedRealisation {
                name: "w-norm".into(),
                element: "w".into(),
                attribute: "norm".into(),
                views: vec!["reading".into()],
            },
            CreatedRealisation {
                name: "pc-xml-norm".into(),
                element: "pc".into(),
                attribute: "xml:norm".into(),
                views: vec!["reading".into()],
            },
        ]
    );
    let names: Vec<&str> = doc.project.realisation.iter().map(|r| r.name().as_str()).collect();
    // The TEI default declaration follows: a stored declaration replaces it, and the document had
    // no stored profile.
    assert_eq!(names[..2], ["w-norm", "pc-xml-norm"]);
    assert_eq!(names.len(), 2 + tei_default_declaration().len());
    assert!(doc.views[0].config.iter().all(|e| e.key != "text.from_attribute"));
    let setting = doc.views[0]
        .config
        .iter()
        .find(|e| e.key == "view.realisation")
        .expect("setting");
    let json: serde_json::Value = serde_json::from_str(&setting.value).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "w-norm": {"level": "norm", "substitute": true},
            "pc-xml-norm": {"level": "xml:norm", "substitute": true},
        })
    );
}

#[test]
fn test_convert_text_from_attribute_shares_a_realisation_across_views_and_keeps_existing_settings() {
    let existing = r#"{"w-norm":{"level":"text"},"other":{"level":"all"}}"#;
    let text = doc_text(
        13,
        70,
        vec![
            view_named("a", &[("text.from_attribute", r#"[{"element":"w","attribute":"norm"}]"#)]),
            view_named(
                "b",
                &[
                    (
                        "text.from_attribute",
                        r#"[{"element":"w","attribute":"norm"},{"element":"w","attribute":"reg"}]"#,
                    ),
                    ("view.realisation", existing),
                ],
            ),
        ],
    );
    let (_, created) = converted_realisations(&text);
    let summary: Vec<(&str, &[String])> = created.iter().map(|c| (c.name.as_str(), c.views.as_slice())).collect();
    assert_eq!(
        summary,
        [
            ("w-norm", &["a".to_string(), "b".to_string()][..]),
            ("w-reg", &["b".to_string()][..]),
        ]
    );
    let out = match convert_config(&text, None).unwrap() {
        Conversion::Rewritten { text, .. } => text,
        Conversion::Unchanged => panic!("expected a rewrite"),
    };
    let doc: toml::Table = out.parse().unwrap();
    let views = doc["views"].as_array().unwrap();
    let setting = |view: &toml::Value| -> serde_json::Value {
        let entry = view["config"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["key"].as_str() == Some("view.realisation"));
        serde_json::from_str(entry.unwrap()["value"].as_str().unwrap()).unwrap()
    };
    let b = setting(&views[1]);
    assert_eq!(b["w-norm"], serde_json::json!({"level": "norm", "substitute": true}));
    assert_eq!(b["w-reg"], serde_json::json!({"level": "reg", "substitute": true}));
    assert_eq!(b["other"], serde_json::json!({"level": "all"}));
}

#[test]
fn test_convert_text_from_attribute_names_avoid_a_declared_realisation() {
    let text = doc_with(14, 70, |doc| {
        doc.project.realisation =
            serde_json::from_str(r#"[{"name":"w-norm","places":[{"element":"choice","forms":["sic","corr"]}]}]"#)
                .unwrap();
        doc.views = vec![view(
            &[],
            &[("text.from_attribute", r#"[{"element":"w","attribute":"norm"}]"#)],
        )];
    });
    let (doc, created) = converted_realisations(&text);
    assert_eq!(created[0].name, "w-norm-2");
    assert_eq!(doc.project.realisation.len(), 2);
}

fn leftovers_of(text: &str) -> Vec<(String, String)> {
    match convert_config(text, None).expect("convert") {
        Conversion::Rewritten { leftovers, .. } => leftovers.into_iter().map(|l| (l.location, l.token)).collect(),
        Conversion::Unchanged => panic!("expected a rewrite"),
    }
}

#[test]
fn test_convert_text_from_attribute_reserved_attribute_is_a_leftover_not_a_realisation() {
    let rules =
        r#"[{"element":"w","attribute":"text"},{"element":"w","attribute":"none"},{"element":"w","attribute":"norm"}]"#;
    let text = doc_text(14, 70, vec![view(&[], &[("text.from_attribute", rules)])]);
    let (doc, created) = converted_realisations(&text);
    let names: Vec<&str> = created.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["w-norm"]);
    assert_eq!(doc.project.realisation.len(), 1 + tei_default_declaration().len());
    let left = leftovers_of(&text);
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left
        .iter()
        .all(|(location, _)| location == "views[reading].config[text.from_attribute]"));
    assert!(left[0].1.contains("\"text\"") && left[1].1.contains("\"none\""), "{left:?}");
}

#[test]
fn test_convert_text_from_attribute_invalid_attribute_name_is_a_leftover() {
    let rules = r#"[{"element":"w","attribute":"a b"}]"#;
    let text = doc_text(14, 70, vec![view(&[], &[("text.from_attribute", rules)])]);
    let (_, created) = converted_realisations(&text);
    assert!(created.is_empty());
    assert_eq!(leftovers_of(&text).len(), 1);
}

#[test]
fn test_convert_text_from_attribute_non_string_value_refused_naming_the_key() {
    let text = doc_text(14, 70, vec![view(&[], &[("text.from_attribute", "x")])]);
    let at = text.find("key = \"text.from_attribute\"").expect("entry");
    let value = at + text[at..].find("value = ").expect("value");
    let end = value + text[value..].find('\n').expect("line end");
    let text = format!("{}value = 5{}", &text[..value], &text[end..]);
    let err = convert_config(&text, None).unwrap_err();
    assert!(err.to_string().contains("text.from_attribute"), "{err}");
}

#[test]
fn test_convert_text_from_attribute_malformed_rules_refused_naming_the_key() {
    let text = doc_text(14, 70, vec![view(&[], &[("text.from_attribute", "not json")])]);
    let err = convert_config(&text, None).unwrap_err();
    assert!(err.to_string().contains("text.from_attribute"), "{err}");
}

// ===== Search profile ==================================================

/// A format 14 document whose project stores the search profile `profile` (the rest of the
/// `[project.search_profile]` table, after its `version`), with views `views`.
fn with_profile(format: u32, views: Vec<ViewDoc>, profile: &str) -> String {
    let text = doc_text(
        format,
        if format == CONFIG_FORMAT_VERSION {
            SCHEMA_VERSION
        } else {
            70
        },
        views,
    );
    format!("{text}\n[project.search_profile]\nversion = 1\n{profile}")
}

fn converted_places(text: &str) -> (ConfigDoc, Vec<CreatedRealisation>, Vec<CreatedPlace>, Vec<Leftover>) {
    match convert_config(text, None).expect("convert") {
        Conversion::Rewritten { text, realisations, places, leftovers, .. } => {
            (parse(&text), realisations, places, leftovers)
        }
        Conversion::Unchanged => panic!("expected a rewrite"),
    }
}

fn rule<'a>(doc: &'a ConfigDoc, element: &str) -> Option<&'a datei_store_build::ir::search_profile::Rule> {
    doc.project
        .search_profile
        .as_ref()
        .and_then(|p| p.rule.iter().find(|r| r.element == element))
}

fn declared(doc: &ConfigDoc) -> Vec<String> {
    use datei_store_build::config::realisation::PlaceKind;
    doc.project
        .realisation
        .iter()
        .flat_map(|r| r.places().iter().map(move |p| (r.name().as_str().to_string(), p)))
        .map(|(name, p)| match p.kind() {
            PlaceKind::Value { attribute } => format!("{name}: {}/@{}", p.element().as_str(), attribute.as_str()),
            PlaceKind::Pair { forms } => {
                let forms: Vec<&str> = forms.iter().map(|f| f.as_str()).collect();
                format!("{name}: {}/{}", p.element().as_str(), forms.join("|"))
            }
            PlaceKind::Optional => format!("{name}: {}", p.element().as_str()),
        })
        .collect()
}

const OLD_PROFILE: &str = r#"
[[project.search_profile.rule]]
element = "w"
kind = "split"
normalized_from = "norm"

[[project.search_profile.rule]]
element = "choice"
kind = "variants"
inner_whitespace = "formatting"
children = [{ element = "am", role = "omit" }]

[[project.search_profile.rule]]
element = "subst"
kind = "variants"
inner_whitespace = "formatting"

[[project.search_profile.rule]]
element = "am"
kind = "omit"

[[project.search_profile.rule]]
element = "del"
kind = "optional"

[[project.search_profile.rule]]
element = "supplied"
kind = "optional"
"#;

#[test]
fn test_convert_profile_normalized_from_becomes_a_value_realisation() {
    let text = with_profile(
        14,
        vec![view(&[], &[])],
        "[[project.search_profile.rule]]\nelement = \"w\"\nkind = \"split\"\nnormalized_from = \"norm\"\n",
    );
    let (doc, created, places, leftovers) = converted_places(&text);
    assert_eq!(declared(&doc), ["w-norm: w/@norm"]);
    assert_eq!((created[0].name.as_str(), created[0].views.len()), ("w-norm", 0));
    assert!(places.is_empty() && leftovers.is_empty(), "{places:?} {leftovers:?}");
    let w = rule(&doc, "w").expect("the rule stays");
    assert_eq!(w.kind, datei_store_build::ir::search_profile::RuleKind::Split);
}

#[test]
fn test_convert_profile_normalized_from_shares_the_realisation_of_text_from_attribute() {
    let text = with_profile(
        14,
        vec![view(
            &[],
            &[("text.from_attribute", r#"[{"element":"w","attribute":"norm"}]"#)],
        )],
        "[[project.search_profile.rule]]\nelement = \"w\"\nkind = \"split\"\nnormalized_from = \"norm\"\n",
    );
    let (doc, created, _, _) = converted_places(&text);
    assert_eq!(declared(&doc), ["w-norm: w/@norm"]);
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].views, ["reading"]);
}

#[test]
fn test_convert_profile_variants_and_optional_become_places_and_keep_the_rest_of_the_rule() {
    use datei_store_build::ir::search_profile::{InnerWhitespace, RuleKind};
    let (doc, _, places, leftovers) = converted_places(&with_profile(14, vec![view(&[], &[])], OLD_PROFILE));
    assert_eq!(
        declared(&doc),
        [
            "w-norm: w/@norm",
            "corrections: choice/sic|corr",
            "abbreviations: choice/abbr|expan",
            "regularisation: choice/orig|reg",
            "substitution: subst/del|add",
            "deletions: del",
            "supplied-text: supplied",
        ]
    );
    assert_eq!(places.len(), 6);
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let choice = rule(&doc, "choice").expect("kept for its whitespace and child roles");
    assert_eq!(choice.kind, RuleKind::Join);
    assert_eq!(choice.inner_whitespace, Some(InnerWhitespace::Formatting));
    assert_eq!(choice.children.len(), 1);
    assert!(rule(&doc, "subst").is_some_and(|r| r.inner_whitespace.is_some()));
    assert_eq!(rule(&doc, "am").map(|r| r.kind), Some(RuleKind::Omit));
    assert!(
        rule(&doc, "del").is_none() && rule(&doc, "supplied").is_none(),
        "bare rules are dropped"
    );
    assert_eq!(rule(&doc, "w").map(|r| r.kind), Some(RuleKind::Split));
}

#[test]
fn test_convert_profile_variants_with_listed_readings_give_one_place_of_them() {
    let profile = r#"
[[project.search_profile.rule]]
element = "choice"
kind = "variants"
children = [{ element = "sic", role = "reading" }, { element = "corr", role = "reading" }, { element = "am", role = "omit" }]

[[project.search_profile.rule]]
element = "group"
kind = "variants"
children = [{ element = "left", role = "reading" }, { element = "right", role = "reading" }]
"#;
    let (doc, _, places, leftovers) = converted_places(&with_profile(14, vec![view(&[], &[])], profile));
    assert_eq!(
        declared(&doc),
        ["corrections: choice/sic|corr", "group-left-right: group/left|right"]
    );
    assert_eq!(places.len(), 2);
    assert!(leftovers.is_empty(), "{leftovers:?}");
    assert_eq!(
        rule(&doc, "choice").map(|r| r.children.len()),
        Some(1),
        "only the omit role stays"
    );
    assert!(rule(&doc, "group").is_none());
}

#[test]
fn test_convert_profile_variants_without_readings_or_tei_pairs_is_a_leftover() {
    let profile = "[[project.search_profile.rule]]\nelement = \"unknown\"\nkind = \"variants\"\n";
    let (doc, _, places, leftovers) = converted_places(&with_profile(14, vec![view(&[], &[])], profile));
    assert!(places.is_empty() && doc.project.realisation.is_empty());
    assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    assert_eq!(leftovers[0].location, "project.search_profile.rule[unknown]");
    assert!(rule(&doc, "unknown").is_none());
}

#[test]
fn test_convert_profile_rule_predicates_are_reported_and_not_carried_over() {
    let profile = r#"
[[project.search_profile.rule]]
element = "choice"
kind = "variants"

[project.search_profile.rule.attr]
name = "type"
equals = "a"
"#;
    let (doc, _, places, leftovers) = converted_places(&with_profile(14, vec![view(&[], &[])], profile));
    assert_eq!(places.len(), 3);
    assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    assert!(leftovers[0].token.contains("predicate"), "{leftovers:?}");
    assert!(rule(&doc, "choice").is_none());
}

#[test]
fn test_convert_profile_absent_lifts_nothing() {
    let text = doc_text(14, 70, vec![view(&[], &[])]);
    let (doc, created, places, leftovers) = converted_places(&text);
    assert!(doc.project.realisation.is_empty() && doc.project.search_profile.is_none());
    assert!(created.is_empty() && places.is_empty() && leftovers.is_empty());
}

#[test]
fn test_convert_profile_without_lifted_keys_is_left_as_written() {
    let profile = "[[project.search_profile.rule]]\nelement = \"note\"\nkind = \"omit\"\n";
    let (doc, created, places, _) = converted_places(&with_profile(14, vec![view(&[], &[])], profile));
    assert!(doc.project.realisation.is_empty() && created.is_empty() && places.is_empty());
    assert!(rule(&doc, "note").is_some());
}

#[test]
fn test_convert_profile_places_avoid_a_declared_realisation_and_its_places() {
    let text = doc_with(14, 70, |doc| {
        doc.project.realisation = serde_json::from_str(
            r#"[{"name":"corrections","places":[{"element":"del","optional":true}]},
                {"name":"mine","places":[{"element":"choice","forms":["abbr","expan"]}]}]"#,
        )
        .unwrap();
    });
    let text = format!(
        "{text}\n[project.search_profile]\nversion = 1\n[[project.search_profile.rule]]\nelement = \"choice\"\nkind = \"variants\"\n"
    );
    let (doc, ..) = converted_places(&text);
    let names: Vec<String> = declared(&doc);
    assert!(names.contains(&"corrections-2: choice/sic|corr".to_string()), "{names:?}");
}

#[test]
fn test_convert_text_from_attribute_without_a_profile_keeps_the_tei_default_declaration() {
    let text = doc_text(14, 70, vec![view(&[], &[("text.from_attribute", RULES)])]);
    let (doc, _, places, _) = converted_places(&text);
    assert_eq!(places.len(), tei_default_declaration().len());
    assert!(declared(&doc).contains(&"corrections: choice/sic|corr".to_string()));
}

#[test]
fn test_current_document_with_a_removed_profile_key_or_kind_is_refused_naming_it() {
    for (profile, named) in [
        ("[[project.search_profile.rule]]\nelement = \"w\"\nkind = \"split\"\nnormalized_from = \"norm\"\n", "normalized_from"),
        ("[[project.search_profile.rule]]\nelement = \"choice\"\nkind = \"variants\"\n", "variants"),
        ("[[project.search_profile.rule]]\nelement = \"del\"\nkind = \"optional\"\n", "optional"),
        (
            "[[project.search_profile.rule]]\nelement = \"choice\"\nchildren = [{ element = \"sic\", role = \"reading\" }]\n",
            "reading",
        ),
    ] {
        let text = with_profile(CONFIG_FORMAT_VERSION, vec![view(&[], &[])], profile);
        let err = ConfigDoc::parse(&text).expect_err("refused");
        let message = err.to_string();
        assert!(message.contains(named), "{named}: {message}");
        assert!(message.contains("converter"), "{named}: {message}");
    }
}

#[test]
fn test_converted_document_with_the_old_profile_parses_and_applies() {
    let text = with_profile(14, vec![], OLD_PROFILE);
    let Conversion::Rewritten { text, .. } = convert_config(&text, None).expect("convert") else {
        panic!("expected a rewrite");
    };
    let doc = parse(&text);
    config_doc::validate_definitions(&doc).expect("valid");
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).unwrap();
    db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .expect("apply");
    let stored = db.get_search_profile().expect("profile");
    assert!(stored.rule.iter().any(|r| r.element == "choice"));
    let exported = db
        .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
        .unwrap();
    assert_eq!(exported.project.realisation.len(), doc.project.realisation.len());
}

#[test]
fn test_convert_inline_config_with_a_non_table_entry_before_the_target_removes_the_target() {
    let base = doc_text(14, 70, vec![view(&[], &[])]);
    let text = base.replacen(
        "config = []\n",
        &format!(
            "config = [1, {{ key = \"other\", value = \"kept\" }}, {{ key = \"text.from_attribute\", value = '{RULES}' }}]\n"
        ),
        1,
    );
    // The converted document keeps the non-table entry, which the output check refuses; what it
    // names is the entries that remain.
    let Err(IrError::ConfigConvertOutput(message)) = convert_config(&text, None) else {
        panic!("expected the output check to refuse the non-table entry");
    };
    assert!(message.contains(r#"{ key = "other", value = "kept" }"#), "{message}");
    assert!(!message.contains("text.from_attribute"), "{message}");
}

#[test]
fn test_convert_inline_profile_rules_with_a_non_table_entry_before_a_lifted_rule_drop_that_rule() {
    let profile = "rule = [1, { element = \"keep\", kind = \"join\" }, { element = \"del\", kind = \"optional\" }]\n";
    let text = with_profile(14, vec![view(&[], &[])], profile);
    // The converted document holds the non-table entry, which the output check refuses; what it
    // names is the rules that remain.
    let Err(IrError::ConfigConvertOutput(message)) = convert_config(&text, None) else {
        panic!("expected the output check to refuse the non-table rule");
    };
    assert!(
        message.contains(r#"rule = [1, { element = "keep", kind = "join" }]"#),
        "{message}"
    );
    assert!(!message.contains("optional"), "{message}");
}
