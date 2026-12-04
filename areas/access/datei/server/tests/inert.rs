//! A deposited edition cannot run script in a reader's browser: a `<script>` element (TEI's or
//! XHTML's), an `on*` attribute, and `javascript:` in `@target` and `@ref` render inert.

use datei_server_testing::{build_model, Names};
use datei_web::files::{FileRole, LogicalPath, ProjectFiles};
use datei_web::ir::config_doc::{ConfigDoc, ItemDoc, PageSetupDoc, SlotDoc};
use regex::Regex;

use crate::golden_crawl::GOLDEN;
use crate::support::{get, router_over};

/// `a/one.xml` of the fixture, with every way the test knows to ask for script.
const HOSTILE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>One</title></titleStmt><publicationStmt><p>P</p></publicationStmt><sourceDesc><p>S</p></sourceDesc></fileDesc></teiHeader><text><body><p xml:id="x" onclick="alert(1)">Hello <ref target="javascript:alert(2)" onmouseover="alert(3)">there</ref> <persName ref="javascript:alert(4)">Eve</persName> <ref target=" JavaScript:alert(5)">again</ref><script>alert(6)</script><script xmlns="http://www.w3.org/1999/xhtml">alert(7)</script></p></body></text></TEI>"#;

/// The reading page of a unit holding [`HOSTILE`], its `<head>` cut off.
async fn hostile_unit() -> String {
    let dir = tempfile::TempDir::new().unwrap();
    let mut project = datei_store_build_testing::builder_where(|path| path != "a/one.xml");
    project
        .insert(
            LogicalPath::new("a/one.xml").unwrap(),
            FileRole::Edition,
            HOSTILE.as_bytes().to_vec(),
        )
        .unwrap();
    let files = ProjectFiles::open(project.into_source()).unwrap();
    let mut doc = ConfigDoc::parse(&std::fs::read_to_string(format!("{GOLDEN}/datei.toml")).unwrap()).unwrap();
    paint_text(&mut doc, "main");
    build_model(dir.path(), "0001", &files, &doc);
    let (_dir, router) = router_over(dir, &[], Names::default()).await;
    for route in ["main/chunk/0", "main/chunk/1", "main/chunk/2", "driven/chunk/0"] {
        let (status, _, page) = get(&router, &format!("/datei/0001/{route}")).await;
        let page = String::from_utf8(page).unwrap();
        let body = page.split_once("</head>").map(|(_, body)| body.to_string()).unwrap_or_default();
        if status == 200 && body.contains("Eve") {
            return body;
        }
    }
    panic!("no unit holds the hostile file");
}

/// Gives `view` a page setup of one full-width item bound to a text slot picking `<text>`, so its
/// units paint the edition (the fixture's views paint an empty grid).
fn paint_text(doc: &mut ConfigDoc, view: &str) {
    let view = doc.views.iter_mut().find(|v| v.name == view).expect("the view");
    let slot = SlotDoc {
        name: "text".into(),
        kind: "text".into(),
        dt_table: None,
        ignore_chunk_boundaries: false,
        dom_equivalent: false,
        keep_only_targets_of_chunk_refs: false,
        keep_only_sources_linking_to_chunk: false,
        unreached_entries: Default::default(),
        picker_element: "text".into(),
        picker_attributes_json: None,
    };
    let item = ItemDoc {
        row_index: 0,
        col_start: 0,
        col_span: 12,
        row_span: 1,
        slot_name: Some("text".into()),
        hideable: false,
        toggle_label: String::new(),
    };
    view.page_setup = Some(PageSetupDoc { slots: vec![slot], items: vec![item] });
}

#[tokio::test]
async fn deposited_script_event_handlers_and_javascript_urls_render_inert() {
    let body = hostile_unit().await;
    // They arrive, as data: the TEI attributes as `data-*`, the elements as `tei-*`.
    assert!(body.contains(r#"data-onclick="alert(1)""#), "{body}");
    assert!(body.contains(r#"data-target="javascript:alert(2)""#), "{body}");
    assert!(body.contains(r#"data-ref="javascript:alert(4)""#), "{body}");
    assert!(body.contains("<tei-script"), "{body}");
    assert!(!Regex::new(r"(?i)<script").unwrap().is_match(&body), "a script element: {body}");
    let handler = Regex::new(r#"(?i)[\s"'/]on[a-z]+\s*="#).unwrap();
    assert!(!handler.is_match(&body), "an event handler attribute: {body}");
    let url = Regex::new(r#"(?i)(href|src|action|formaction)\s*=\s*["']?\s*javascript:"#).unwrap();
    assert!(!url.is_match(&body), "a javascript: URL: {body}");
}
