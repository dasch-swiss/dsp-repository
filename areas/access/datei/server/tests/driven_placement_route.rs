//! Where a `file_driven` view's windows send a reader: `?at=` serves the
//! window a node is placed in, and the reader search routes a word to
//! every window holding the node it stands in.

#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_server::serve::ServeState;
use datei_store_build::ir::cross_view::{holding_units_with_extents, node_targets_bulk, UnitExtents};
use datei_store_build::ir::readonly::{JournalMode, ReadDb, ReadModel};
use datei_store_build::ir::types::{NodeId, SlotKind};
use datei_store_build::ir::view_config::{self, DisplayUnitKind, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{db as ir_db, driven_grid_read, driving_file, page_setup, search_index, IrDb, IrError};
use datei_store_build::odd::conflict::ConflictMap;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;

const TEI: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>
<ab xml:id="v0">zyzero</ab>
<div xml:id="d1"><ab xml:id="v1">zyone <seg xml:id="s1">zytwo</seg></ab><ab xml:id="v2">zythree</ab></div>
<seg xml:id="n1">zyfour</seg>
<ab xml:id="loose">zyfive</ab>
</body></text></TEI>"#;

/// Window `i` is `w{i}`. Cells nest (`w1` ⊃ `w5` ⊃ `w2`) and overlap (`w3`
/// inside `w1`), `n1` is reached by `<ptr>` from two windows, and `w4`
/// resolves to nothing.
const DRIVING: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc>
  <titleStmt><title>D</title></titleStmt>
  <sourceDesc><listWit><witness xml:id="wA"/></listWit></sourceDesc>
</fileDesc></teiHeader><standOff>
  <linkGrp type="alignment" xml:id="w0" domains="#wA"><link xml:id="l0" target="a.xml#v0"/></linkGrp>
  <linkGrp type="alignment" xml:id="w1" domains="#wA"><link xml:id="l1" target="a.xml#d1"/></linkGrp>
  <linkGrp type="alignment" xml:id="w2" domains="#wA">
    <link xml:id="l2" target="a.xml#s1"/><ptr xml:id="t2" target="a.xml#n1"/>
  </linkGrp>
  <linkGrp type="alignment" xml:id="w3" domains="#wA">
    <link xml:id="l3" target="a.xml#v2"/><ptr xml:id="t3" target="a.xml#n1"/>
  </linkGrp>
  <linkGrp type="alignment" xml:id="w4" domains="#wA"><link xml:id="l4" target="a.xml#missing"/></linkGrp>
  <linkGrp type="alignment" xml:id="w5" domains="#wA"><link xml:id="l5" target="a.xml#v1"/></linkGrp>
</standOff></TEI>"##;

/// Each word of [`TEI`] with the `xml:id` of the element it stands in.
const WORDS: &[(&str, &str)] = &[
    ("zyzero", "v0"),
    ("zyone", "v1"),
    ("zytwo", "s1"),
    ("zythree", "v2"),
    ("zyfour", "n1"),
    ("zyfive", "loose"),
];

/// A published edition: the view `Driven` with [`DRIVING`], indexed, and
/// the `file_driven` view `Bare` over the same file with no driving file.
fn assets() -> TempDir {
    let work = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&work.path().join(".tei-ir.sqlite")).expect("open");
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    db.load_source_file(sf, TEI, &ConflictMap::default()).expect("load");
    for label in ["Driven", "Bare"] {
        // The index refuses a driven view without windows: it is built first.
        if label == "Bare" {
            search_index::build(&mut db, |_| {}).expect("build");
        }
        let view = db.ensure_view(label).expect("view");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
        db.with_lifecycle_tx(|tx| {
            view_config::set::<String>(
                tx,
                view,
                &ViewConfigKey::ViewDisplayUnitKind,
                &DisplayUnitKind::FileDriven.as_sql().to_string(),
            )?;
            if label == "Driven" {
                driving_file::load(tx.conn(), view, "d.xml", DRIVING)?;
            }
            page_setup::seed_default(tx.conn(), view)?;
            let item = page_setup::list_grid_items(tx.conn(), view)?[0].id;
            let slot = page_setup::create_slot(
                tx.conn(),
                view,
                "syn",
                SlotKind::FileDriven,
                page_setup::SlotFlags::default(),
                "text",
                None,
            )?;
            page_setup::bind_item_to_slot(tx.conn(), item, Some(slot))?;
            Ok::<(), IrError>(())
        })
        .expect("view setup");
    }
    db.close().expect("close");
    support::publish_all(work.path(), &support::shortcode("0001"))
}

async fn state(assets: &TempDir) -> Arc<ServeState> {
    let config = HashMap::from([(support::shortcode("0001"), "Edition".into())]);
    Arc::new(support::state(assets.path(), config, Default::default()).await.expect("state"))
}

async fn get(state: &Arc<ServeState>, uri: &str) -> (StatusCode, String) {
    let resp = support::mount(state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&body).to_string())
}

async fn read_model(assets: &TempDir) -> ReadModel {
    ReadModel::open(&assets.path().join("0001.sqlite"), JournalMode::Rollback)
        .await
        .expect("open")
}

/// The slug of the view labelled `label`, and the durable id of the element
/// with each of the `xml_ids`.
async fn slug_and_ids(assets: &TempDir, label: &'static str, xml_ids: &[&str]) -> (String, Vec<String>) {
    let xml_ids: Vec<String> = xml_ids.iter().map(|x| x.to_string()).collect();
    read_model(assets)
        .await
        .with_read_conn(move |c| {
            let slug = ir_db::list_views_with_slug_and_label_in_conn(c)?
                .into_iter()
                .find(|(_, _, l)| l == label)
                .map(|(_, slug, _)| slug)
                .expect("a view");
            let ids = xml_ids
                .iter()
                .map(|x| c.query_row("SELECT durable_id FROM nodes WHERE xml_id = ?1", [x], |r| r.get(0)))
                .collect::<Result<_, _>>()?;
            Ok::<_, IrError>((slug, ids))
        })
        .await
        .expect("read")
}

/// The words of [`TEI`] the page at `uri` paints.
async fn painted(state: &Arc<ServeState>, uri: &str) -> Vec<&'static str> {
    let (status, body) = get(state, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    WORDS.iter().map(|(w, _)| *w).filter(|w| body.contains(w)).collect()
}

#[tokio::test]
async fn at_serves_the_lowest_window_holding_the_node() {
    let assets = assets();
    let state = state(&assets).await;
    let (slug, ids) = slug_and_ids(&assets, "Driven", &["n1", "v2", "loose"]).await;
    let unit = format!("/0001/{slug}/chunk/0");
    let window = |w: &str| format!("/0001/{slug}?w={w}");

    // `n1` is held by `w2` and `w3`, `v2` by `w1` and `w3`.
    for (id, lowest) in [(&ids[0], "w2"), (&ids[1], "w1")] {
        let served = painted(&state, &format!("{unit}?at={id}")).await;
        assert_eq!(served, painted(&state, &window(lowest)).await, "{id}");
        assert_ne!(served, painted(&state, &unit).await, "{id}");
    }

    let held_by_none = painted(&state, &format!("{unit}?at={}", ids[2])).await;
    assert_eq!(held_by_none, painted(&state, &window("w0")).await);

    let by_window = painted(&state, &format!("{unit}?w=w3&at={}", ids[0])).await;
    assert_eq!(by_window, painted(&state, &window("w3")).await);
    assert_ne!(by_window, painted(&state, &window("w2")).await);
}

/// Such a view has no unit at any position: `?at=` leaves position 0, which
/// answers as it does without it.
#[tokio::test]
async fn at_keeps_the_position_in_a_driven_view_without_a_driving_file() {
    let assets = assets();
    let state = state(&assets).await;
    let (slug, ids) = slug_and_ids(&assets, "Bare", &["v2"]).await;
    let unit = format!("/0001/{slug}/chunk/0");
    let (status, _) = get(&state, &format!("{unit}?at={}", ids[0])).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(status, get(&state, &unit).await.0);
}

#[tokio::test]
async fn search_routes_a_word_to_the_windows_that_hold_its_node() {
    let assets = assets();
    let state = state(&assets).await;
    let xml_ids: Vec<&str> = WORDS.iter().map(|(_, x)| *x).collect();
    let (slug, _) = slug_and_ids(&assets, "Driven", &[]).await;

    let owned: Vec<String> = xml_ids.iter().map(|x| x.to_string()).collect();
    let held: Vec<BTreeSet<String>> = read_model(&assets)
        .await
        .with_read_conn(move |c| {
            let (view, _, _) = ir_db::list_views_with_slug_and_label_in_conn(c)?
                .into_iter()
                .find(|(_, _, l)| l == "Driven")
                .expect("a view");
            let windows = driven_grid_read::list_driven_windows_ordered(c, view)?;
            let nodes: Vec<NodeId> = owned
                .iter()
                .map(|x| c.query_row("SELECT id FROM nodes WHERE xml_id = ?1", [x], |r| r.get(0).map(NodeId)))
                .collect::<Result<_, _>>()?;
            let targets = node_targets_bulk(c, &nodes)?;
            let targets: Vec<_> = nodes.iter().map(|n| targets[n]).collect();
            let units = holding_units_with_extents(c, view, &targets, &mut UnitExtents::default())?;
            Ok::<_, IrError>(
                nodes
                    .iter()
                    .map(|n| {
                        units
                            .get(n)
                            .map(|u| u.iter().map(|&i| windows[i].window_id.clone()).collect())
                            .unwrap_or_default()
                    })
                    .collect(),
            )
        })
        .await
        .expect("holding units");
    // The fixture holds nodes in several windows, in one and in none.
    let sizes: Vec<usize> = held.iter().map(BTreeSet::len).collect();
    assert_eq!(sizes, [1, 2, 3, 2, 2, 0]);

    let prefix = format!("href=\"/0001/{slug}?w=");
    for ((word, xml_id), held) in WORDS.iter().zip(&held) {
        let (status, html) = get(&state, &format!("/0001/search?q={word}")).await;
        assert_eq!(status, StatusCode::OK, "{html}");
        let routed: BTreeSet<String> = html
            .split(&prefix)
            .skip(1)
            .map(|rest| rest.split(['&', '#', '"']).next().expect("a window id").to_string())
            .collect();
        assert_eq!(&routed, held, "{word} in {xml_id}");
    }
}
