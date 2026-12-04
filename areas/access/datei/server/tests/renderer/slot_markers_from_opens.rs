//! Slot markers are stamped from the cell's rendered `Open` events.
//!
//! Which elements carry `datei-slot-{name}` depends on `dom_equivalent`
//! and on where each element sits relative to the picker subtree: the
//! reopened ancestor chain exists only under `dom_equivalent` (and then
//! carries the marker); a carried-in milestone element carries it only
//! when it lies inside the picker subtree.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, PointerConfig, SlotKind, SourceFileId, ViewId};
use datei_web::viewer::{HighlightSpec, RequestParams, HIGHLIGHT_CLASS};
use tempfile::NamedTempFile;

use crate::support::render::RenderExt;

fn seed(
    fixture: &str,
    flags: page_setup::SlotFlags,
    picker: &str,
    split_at_pb: bool,
) -> (NamedTempFile, IrDb, ViewId, SourceFileId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    db.set_pointer_config(&PointerConfig::PositiveList { attributes: vec!["ref".to_string()], elements: None })
        .unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, fixture, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.resolve_references().unwrap();
    let view = db.ensure_view("v").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
    if split_at_pb {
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
                &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
                &"pb".to_string(),
            )?;
            Ok::<(), IrError>(())
        })
        .unwrap();
    }
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    db.with_lifecycle_tx(|tx| {
        page_setup::ensure_grid(tx.conn(), view)?;
        let item = page_setup::add_first_row(tx.conn(), view)?;
        let slot = page_setup::create_slot(tx.conn(), view, "body", SlotKind::Text, flags, picker, None)?;
        page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    (tmp, db, view, sf)
}

/// The opening tag that starts at the first occurrence of `<name`.
fn open_tag<'a>(html: &'a str, name: &str) -> &'a str {
    let start = html.find(&format!("<{name}")).unwrap_or_else(|| panic!("no <{name} in {html}"));
    &html[start..start + html[start..].find('>').unwrap()]
}

fn flags(dom_equivalent: bool) -> page_setup::SlotFlags {
    page_setup::SlotFlags { dom_equivalent, ..page_setup::SlotFlags::default() }
}

const PLAIN: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><p>alpha</p></body></text>
</TEI>"##;

#[test]
fn a_reopened_ancestor_carries_the_slot_class_only_under_dom_equivalent() {
    let (_tmp, db, view, _sf) = seed(PLAIN, flags(true), "body", false);
    let html = db.render_html_for_chunk(view, 0).unwrap();
    for name in ["tei-tei", "tei-text", "tei-body", "tei-p"] {
        assert!(
            open_tag(&html, name).contains("datei-slot-body"),
            "<{name}> carries the slot class under dom_equivalent: {html}"
        );
    }

    // Without it nothing above the picker is rendered, so no class can
    // land there; the picker and its descendants still carry it.
    let (_tmp, db, view, _sf) = seed(PLAIN, flags(false), "body", false);
    let html = db.render_html_for_chunk(view, 0).unwrap();
    assert!(!html.contains("<tei-tei") && !html.contains("<tei-text"));
    for name in ["tei-body", "tei-p"] {
        assert!(open_tag(&html, name).contains("datei-slot-body"), "{html}");
    }
}

/// `handShift` is carried in from inside the picker (page 1 of the
/// body); `cb` from the header, outside it.
const CARRY: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>T</title><cb n="h"/></titleStmt></fileDesc></teiHeader>
<text><body>
<pb n="1"/>
<handShift new="#h1"/>
<p>page one</p>
<pb n="2"/>
<p n="a">page two</p>
</body></text>
</TEI>"##;

#[test]
fn a_carried_in_element_carries_the_slot_class_only_inside_the_picker() {
    let (_tmp, mut db, view, _sf) = seed(CARRY, flags(false), "body", true);
    for kind in ["handshift", "cb"] {
        let kind = kind.to_string();
        db.with_lifecycle_tx(|tx| {
            view_config::set::<bool>(tx, view, &ViewConfigKey::MilestonePropCarryIn { kind }, &true)
        })
        .unwrap();
    }
    let mut page2 = String::new();
    for idx in 0..db.list_route_map(view).unwrap().len() {
        let html = db.render_html_for_chunk(view, idx).unwrap();
        if html.contains("data-n=\"a\"") {
            page2 = html;
            break;
        }
    }
    assert!(page2.contains("<tei-handshift"), "carried-in handShift: {page2}");
    assert!(page2.contains("<tei-cb"), "carried-in cb: {page2}");
    assert!(
        open_tag(&page2, "tei-handshift").contains("datei-slot-body"),
        "a carried-in element inside the picker subtree carries the class: {page2}"
    );
    assert!(
        !open_tag(&page2, "tei-cb").contains("datei-slot-body"),
        "a carried-in element outside the picker subtree carries none: {page2}"
    );
}

const KEEP_ONLY: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><div>
<listPerson>
  <person xml:id="p1"><persName>PersonOne</persName></person>
  <person xml:id="p2"><persName>PersonTwo</persName></person>
</listPerson>
<p><persName ref="#p1"/> speaks.</p>
</div></body></text>
</TEI>"##;

#[test]
fn a_highlighted_node_in_a_keep_only_slot_carries_both_classes() {
    let keep_only = page_setup::SlotFlags {
        ignore_chunk_boundaries: true,
        dom_equivalent: false,
        keep_only_targets_of_chunk_refs: true,
        ..page_setup::SlotFlags::default()
    };
    let (_tmp, db, view, _sf) = seed(KEEP_ONLY, keep_only, "listPerson", false);
    let spec = HighlightSpec {
        elem: Some("persname".to_string()),
        highlight: true,
        ..HighlightSpec::default()
    };
    let html = db
        .render_html_for_chunk_with_variants(view, 0, &[], &spec, &RequestParams::default())
        .unwrap();
    assert!(html.contains("PersonOne") && !html.contains("PersonTwo"), "{html}");
    let tag = open_tag(&html, "tei-persname");
    assert!(
        tag.contains(HIGHLIGHT_CLASS) && tag.contains("datei-slot-body"),
        "both the highlight and the slot class on one element: {html}"
    );
}
