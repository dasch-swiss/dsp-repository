//! Path-selected structural splitting: the split target is a containment
//! path of `element[attributes]` segments, and the boundary set is every
//! node matching the leaf segment whose ancestor chain matches the
//! preceding segments. A path pins one containment tier, so nested
//! same-name elements at different tiers are selected independently —
//! the property that lets `<div>` be split by tier without an absolute
//! depth.

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{view_config, IrDb, IrError, ViewConfigKey};
use tempfile::NamedTempFile;

// Two book divs; the first has two chapter divs directly under it, the
// second holds its chapters under an intervening <div type="sub-book">
// (mirrors the reporting corpus, where @type=chapter occurs at two
// containment tiers). Counts: 2 book, 3 chapter total but at two tiers —
// 2 chapters directly under a book, 1 chapter under a sub-book.
const FIXTURE: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text>
<body>
<div type="book">
  <div type="chapter"><p>GEN 1</p></div>
  <div type="chapter"><p>GEN 2</p></div>
</div>
<div type="book">
  <div type="sub-book">
    <div type="chapter"><p>PSA 1</p></div>
  </div>
</div>
</body>
</text>
</TEI>"##;

fn seg(name: &str, ty: Option<&str>) -> datei_store_build::config::SplitSegment {
    let attributes = match ty {
        Some(v) => vec![datei_store_build::ir::types::SlotPickerAttribute {
            attr: "type".to_string(),
            op: datei_store_build::ir::types::SlotPickerAttributeOp::Eq,
            value: Some(v.to_string()),
        }],
        None => Vec::new(),
    };
    datei_store_build::config::SplitSegment { name: name.to_string(), attributes }
}

/// Seed the fixture and split on `path`. Returns the chunk count.
fn chunk_count_for_path(path: Vec<datei_store_build::config::SplitSegment>) -> usize {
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
    let path_json = serde_json::to_string(&path).unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigMode { source_file_id: sf },
            &"per_element".to_string(),
        )?;
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::SplitConfigSplitPath { source_file_id: sf },
            &path_json,
        )?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.list_route_map(view).unwrap().len()
}

#[test]
fn book_path_selects_the_book_tier() {
    // text/body/div[type=book] → the 2 book divs.
    let n = chunk_count_for_path(vec![seg("text", None), seg("body", None), seg("div", Some("book"))]);
    assert_eq!(n, 2, "two book divs → two chunks");
}

#[test]
fn chapter_under_book_path_excludes_the_sub_book_chapter() {
    // text/body/div[book]/div[chapter] → only the 2 chapters directly
    // under a book. The Psalms chapter (under sub-book) is a DIFFERENT
    // path and must NOT be selected — the whole point of path selection.
    let n = chunk_count_for_path(vec![
        seg("text", None),
        seg("body", None),
        seg("div", Some("book")),
        seg("div", Some("chapter")),
    ]);
    assert_eq!(n, 2, "only chapters directly under a book");
}

#[test]
fn chapter_under_sub_book_path_selects_only_the_psalms_chapter() {
    // text/body/div[book]/div[sub-book]/div[chapter] → the 1 chapter
    // nested under a sub-book. A flat `div[type=chapter]` predicate could
    // not tell this tier from the other, and a depth number could not
    // name "chapter" (it is at two depths).
    let n = chunk_count_for_path(vec![
        seg("text", None),
        seg("body", None),
        seg("div", Some("book")),
        seg("div", Some("sub-book")),
        seg("div", Some("chapter")),
    ]);
    assert_eq!(n, 1, "only the chapter under a sub-book");
}
