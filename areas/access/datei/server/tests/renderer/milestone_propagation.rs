//! Phase 3 — render-time milestone propagation (AC-1..AC-7).
//!
//! Renders chunks through the shared viewer and asserts on the emitted
//! `data-ms-{kind}-{attr}` attributes: basic propagation, crossing axes,
//! cross-chunk carry-in onto reopened ancestors, `some`-mode attribute
//! filtering, split-axis suppression, carry-in element, and
//! `<milestone>` per-`@unit` kinds.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, PointerConfig, SourceFileId, ViewId};
use tempfile::NamedTempFile;

use crate::support;
use crate::support::render::RenderExt;

/// Load a single TEI fixture, bind it to a view, and split at `<pb>`
/// (per-element milestone). Returns the open DB + view + source file id.
fn seed(fixture: &str) -> (NamedTempFile, IrDb, ViewId, SourceFileId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, fixture, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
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
        Ok(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    // Every view carries a page setup; the render path requires it.
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();
    (tmp, db, view, sf)
}

fn set_prop(db: &mut IrDb, view: ViewId, kind: &str, mode: &str) {
    let kind = kind.to_string();
    let mode = mode.to_string();
    db.with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &ViewConfigKey::MilestonePropMode { kind }, &mode))
        .unwrap();
}

fn set_prop_attrs(db: &mut IrDb, view: ViewId, kind: &str, attrs: &[&str]) {
    let kind = kind.to_string();
    let json = serde_json::to_string(&attrs.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
    db.with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &ViewConfigKey::MilestonePropAttrs { kind }, &json))
        .unwrap();
}

fn set_carry_in(db: &mut IrDb, view: ViewId, kind: &str, on: bool) {
    let kind = kind.to_string();
    db.with_lifecycle_tx(|tx| view_config::set::<bool>(tx, view, &ViewConfigKey::MilestonePropCarryIn { kind }, &on))
        .unwrap();
}

/// Seed a fixture and set each named kind to `all` propagation. The
/// default is now `none` (empty preset table), so behaviour tests must
/// opt kinds into propagation explicitly.
fn seed_all(fixture: &str, kinds: &[&str]) -> (NamedTempFile, IrDb, ViewId, SourceFileId) {
    let (tmp, mut db, view, sf) = seed(fixture);
    for k in kinds {
        set_prop(&mut db, view, k, "all");
    }
    (tmp, db, view, sf)
}

// AC-1: handShift = all → followers carry data-ms-handshift-new.
// Single page (no split boundary crossed).
#[test]
fn ac1_basic_propagation_handshift() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p>before</p>
<handShift new="#h2"/>
<p>after one</p>
<p>after two</p>
</body></text></TEI>"##;
    let (_tmp, db, view, _sf) = seed_all(fixture, &["handshift"]);
    // Whole file is one chunk (no <pb>), rendered as chunk 0.
    let html = db.render_html_for_chunk(view, 0).unwrap();
    // The two <p> after the handShift carry the active hand; the one
    // before does not.
    let before = html.split("data-new=\"#h2\"").next().unwrap();
    assert!(
        !before.contains("data-ms-handshift-new"),
        "content before the handShift is unstamped: {html}"
    );
    assert!(
        html.matches("data-ms-handshift-new=\"#h2\"").count() >= 2,
        "both <p> after the handShift carry the active hand: {html}"
    );
}

// No milestone element receives ANY data-ms-* — not its own kind, not
// another kind's. Milestones are indicators, not text phenomena;
// propagation targets FOLLOWING (non-milestone) content only.
#[test]
fn milestone_elements_receive_no_propagation() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<handShift new="#h2"/>
<cb xml:id="c1"/>
<p>after both</p>
</body></text></TEI>"##;
    let (_tmp, db, view, _sf) = seed_all(fixture, &["handshift", "cb"]);
    let html = db.render_html_for_chunk(view, 0).unwrap();

    // The <tei-cb> follows a <handShift> — but as a milestone it must
    // carry neither its own (cb) nor the other kind's (handshift)
    // data-ms-*. It keeps only its real data-xml-id.
    let cb = html.split("<tei-cb").nth(1).unwrap();
    let cb_open = &cb[..cb.find('>').unwrap()];
    assert!(cb_open.contains("data-xml-id=\"c1\""), "cb keeps its real attr: {cb_open}");
    assert!(!cb_open.contains("data-ms-"), "milestone <cb> carries NO data-ms-*: {cb_open}");

    // The <handShift> element likewise carries no data-ms-*.
    let hs = html.split("<tei-handshift").nth(1).unwrap();
    let hs_open = &hs[..hs.find('>').unwrap()];
    assert!(
        !hs_open.contains("data-ms-"),
        "milestone <handshift> carries NO data-ms-*: {hs_open}"
    );

    // Following non-milestone content DOES carry both axes.
    let p = html.split("<tei-p").nth(1).unwrap();
    let p_open = &p[..p.find('>').unwrap()];
    assert!(
        p_open.contains("data-ms-handshift-new=\"#h2\"") && p_open.contains("data-ms-cb-xml-id=\"c1\""),
        "content after both milestones carries both axes: {p_open}"
    );
}

// AC-2: cb + handShift both all → a follower carries BOTH axes.
#[test]
fn ac2_crossing_axes_coexist() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<cb xml:id="d007b"/>
<handShift new="#h2"/>
<p>both active</p>
</body></text></TEI>"##;
    let (_tmp, db, view, _sf) = seed_all(fixture, &["cb", "handshift"]);
    let html = db.render_html_for_chunk(view, 0).unwrap();
    // The <p> follows both a <cb> and a <handShift>.
    let p = html.split("<tei-p").nth(1).unwrap();
    let p = p.split("</tei-p>").next().unwrap();
    let p_open = &html[html.find("<tei-p").unwrap()..];
    let p_open = &p_open[..p_open.find('>').unwrap()];
    let _ = p;
    assert!(p_open.contains("data-ms-cb-xml-id=\"d007b\""), "cb axis present: {p_open}");
    assert!(
        p_open.contains("data-ms-handshift-new=\"#h2\""),
        "handShift axis present: {p_open}"
    );
}

// AC-3: carry-in. Split at <pb>; a <handShift> on page 1 governs
// content on page 2. Rendering page 2 alone, the reopened ancestors and
// the pre-in-chunk-shift body carry the page-1 hand; from the in-chunk
// shift onward they carry the new hand.
#[test]
fn ac3_carry_in_on_ancestors_and_body() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb n="1"/>
<handShift new="#h1"/>
<p>page one</p>
<pb n="2"/>
<p n="a">still h1</p>
<handShift new="#h3"/>
<p n="b">now h3</p>
</body></text></TEI>"##;
    let (_tmp, db, view, _sf) = seed_all(fixture, &["handshift"]);
    // chunk 0 = preamble (before first pb) — empty; chunk 1 = page 1;
    // chunk 2 = page 2. Find the page-2 chunk (contains p n="a").
    let chunks = db.list_route_map(view).unwrap();
    let mut page2_html = String::new();
    for idx in 0..chunks.len() {
        let h = db.render_html_for_chunk(view, idx).unwrap();
        if h.contains("data-n=\"a\"") {
            page2_html = h;
            break;
        }
    }
    assert!(!page2_html.is_empty(), "found the page-2 chunk");

    // Reopened ancestor chain carries the carry-in hand (#h1).
    let body_pos = page2_html.find("data-n=\"a\"").unwrap();
    let ancestors = &page2_html[..body_pos];
    assert!(
        ancestors.contains("<tei-body data-ms-handshift-new=\"#h1\"")
            || ancestors.contains("<tei-body") && ancestors.contains("data-ms-handshift-new=\"#h1\""),
        "reopened ancestors carry carry-in #h1: {ancestors}"
    );

    // p n="a" (before the in-chunk shift) carries #h1.
    let pa = &page2_html[body_pos..];
    let pa_open = &pa[..pa.find('>').unwrap()];
    assert!(
        pa_open.contains("data-ms-handshift-new=\"#h1\""),
        "p 'a' carries carry-in #h1: {pa_open}"
    );

    // p n="b" (after the in-chunk shift) carries #h3, not #h1.
    let bpos = page2_html.find("data-n=\"b\"").unwrap();
    let pb = &page2_html[bpos..];
    let pb_open = &pb[..pb.find('>').unwrap()];
    assert!(
        pb_open.contains("data-ms-handshift-new=\"#h3\""),
        "p 'b' carries in-chunk #h3: {pb_open}"
    );
    assert!(!pb_open.contains("#h1"), "p 'b' no longer carries #h1: {pb_open}");
}

// AC-4: pb = some with only n checked → followers carry data-ms-pb-n,
// never data-ms-pb-facs. (pb is not the split element here so it still
// propagates — split at cb instead.)
#[test]
fn ac4_some_mode_filters_attributes() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<cb xml:id="c1"/>
<pb n="6" facs="#f6"/>
<p>after pb</p>
</body></text></TEI>"##;
    // Split at cb so pb is free to propagate.
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    db.set_pointer_config(&PointerConfig::None).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("doc.xml").unwrap(),
            "doc.xml",
            datei_store_build::ir::view_files::ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, fixture, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("V").unwrap();
    db.bind_view_file(view, sf, datei_store_build::ir::view_files::ViewFileKind::Tei, 0)
        .unwrap();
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
            &"cb".to_string(),
        )?;
        Ok(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    // Every view carries a page setup; the render path requires it.
    db.with_lifecycle_tx(|tx| support::seed_default_with_main_text_slot(tx.conn(), view))
        .unwrap();

    set_prop(&mut db, view, "pb", "some");
    set_prop_attrs(&mut db, view, "pb", &["n"]);

    // Render whatever chunk contains the <p>.
    let chunks = db.list_route_map(view).unwrap();
    let mut html = String::new();
    for idx in 0..chunks.len() {
        let h = db.render_html_for_chunk(view, idx).unwrap();
        if h.contains("after pb") {
            html = h;
            break;
        }
    }
    assert!(html.contains("data-ms-pb-n=\"6\""), "n propagates: {html}");
    assert!(
        !html.contains("data-ms-pb-facs"),
        "facs does NOT propagate (some, only n): {html}"
    );
}

// AC-5: pb is the split element → no data-ms-pb-* anywhere, even if set
// to all.
#[test]
fn ac5_split_axis_suppressed() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb n="1"/>
<p>page one</p>
<pb n="2"/>
<p>page two</p>
</body></text></TEI>"##;
    let (_tmp, mut db, view, _sf) = seed(fixture);
    set_prop(&mut db, view, "pb", "all"); // even explicitly all
    let chunks = db.list_route_map(view).unwrap();
    for idx in 0..chunks.len() {
        let html = db.render_html_for_chunk(view, idx).unwrap();
        assert!(
            !html.contains("data-ms-pb-"),
            "split axis pb never propagates (chunk {idx}): {html}"
        );
    }
}

// AC-6: carry-in element ON → a synthetic <tei-handshift> at chunk top,
// additive to the in-chunk one.
#[test]
fn ac6_carry_in_element_additive() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<pb n="1"/>
<handShift new="#h1"/>
<p>page one</p>
<pb n="2"/>
<p n="a">page two</p>
<handShift new="#h9"/>
<p n="b">later</p>
</body></text></TEI>"##;
    let (_tmp, mut db, view, _sf) = seed(fixture);
    set_carry_in(&mut db, view, "handshift", true);

    let chunks = db.list_route_map(view).unwrap();
    let mut page2 = String::new();
    for idx in 0..chunks.len() {
        let h = db.render_html_for_chunk(view, idx).unwrap();
        if h.contains("data-n=\"a\"") {
            page2 = h;
            break;
        }
    }
    assert!(!page2.is_empty());
    // Two <tei-handshift>: the carried-in (#h1) at top + the in-chunk (#h9).
    assert_eq!(
        page2.matches("<tei-handshift").count(),
        2,
        "carried-in + in-chunk handShift: {page2}"
    );
    assert!(page2.contains("data-new=\"#h1\""), "carried-in #h1 present");
    assert!(page2.contains("data-new=\"#h9\""), "in-chunk #h9 present");
    // The carried-in one precedes the in-chunk one.
    let first = page2.find("data-new=\"#h1\"").unwrap();
    let second = page2.find("data-new=\"#h9\"").unwrap();
    assert!(first < second, "carried-in element is at the top");
}

// AC-6b: no upstream occurrence → nothing carried in.
#[test]
fn ac6b_carry_in_element_none_when_no_upstream() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<handShift new="#h1"/>
<p>only page</p>
</body></text></TEI>"##;
    let (_tmp, mut db, view, _sf) = seed(fixture);
    set_carry_in(&mut db, view, "handshift", true);
    let html = db.render_html_for_chunk(view, 0).unwrap();
    // Only the real, in-document handShift — no synthetic carry-in
    // (there is no occurrence before chunk 0's start).
    assert_eq!(
        html.matches("<tei-handshift").count(),
        1,
        "no carry-in element when nothing precedes the chunk: {html}"
    );
}

// AC-7: <milestone> per @unit → two independent axes coexist.
#[test]
fn ac7_milestone_per_unit_independent_axes() {
    let fixture = r##"<?xml version="1.0" encoding="UTF-8"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<milestone unit="chapter" n="1"/>
<milestone unit="verse" n="3"/>
<p>both</p>
</body></text></TEI>"##;
    let (_tmp, db, view, _sf) = seed_all(fixture, &["milestone-chapter", "milestone-verse"]);
    let html = db.render_html_for_chunk(view, 0).unwrap();
    let ppos = html.find("<tei-p").unwrap();
    let p_open = &html[ppos..];
    let p_open = &p_open[..p_open.find('>').unwrap()];
    assert!(p_open.contains("data-ms-milestone-chapter-n=\"1\""), "chapter axis: {p_open}");
    assert!(p_open.contains("data-ms-milestone-verse-n=\"3\""), "verse axis: {p_open}");
}
