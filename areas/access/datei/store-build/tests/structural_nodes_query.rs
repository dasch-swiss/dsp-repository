//! `list_structural_nodes_for_view` returns the division-allow-list
//! element nodes with their parent link and `@type` — the raw material
//! the split picker turns into distinct containment paths. It must
//! include nested divs at every tier (so `body > div > div` is
//! reconstructable) and expose the `@type` that distinguishes tiers.

use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::NamedTempFile;

const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<div type="book">
  <div type="chapter"><p>x</p></div>
</div>
</body>
</text>
</TEI>"##;

const ALLOW: &[&str] = &[
    "text",
    "front",
    "body",
    "back",
    "group",
    "floatingText",
    "div",
    "div1",
    "div2",
    "div3",
    "div4",
    "div5",
    "div6",
    "div7",
];

#[test]
fn returns_structural_nodes_with_type_and_parent_links() {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, FIXTURE, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();

    let nodes = db.list_structural_nodes_for_view(view, ALLOW).unwrap();

    // text, body, and the two divs — four structural nodes; <p> is not
    // on the allow-list.
    let names: Vec<&str> = nodes.iter().map(|n| n.element_name.as_str()).collect();
    assert_eq!(names.iter().filter(|n| **n == "div").count(), 2);
    assert!(names.contains(&"text"));
    assert!(names.contains(&"body"));
    assert!(!names.contains(&"p"), "p is not structural");

    // The two divs carry their distinguishing @type.
    let types: std::collections::BTreeSet<Option<String>> = nodes
        .iter()
        .filter(|n| n.element_name == "div")
        .map(|n| n.type_attr.clone())
        .collect();
    assert!(types.contains(&Some("book".to_string())));
    assert!(types.contains(&Some("chapter".to_string())));

    // The chapter div's parent is the book div — so a containment path
    // body/div[book]/div[chapter] is reconstructable.
    let book = nodes.iter().find(|n| n.type_attr.as_deref() == Some("book")).unwrap();
    let chapter = nodes.iter().find(|n| n.type_attr.as_deref() == Some("chapter")).unwrap();
    assert_eq!(chapter.parent_id, Some(book.id));
}
