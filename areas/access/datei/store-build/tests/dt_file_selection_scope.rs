//! `resolve_scope` honours the tri-state `DtFileSelection` end to end:
//! `All` = every bound TEI file, `None` = no files (paints nothing), `Ids`
//! = the named subset. A two-file view makes the three cases distinct.

use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_scope::resolve_scope;
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, ViewId};
use tempfile::TempDir;

const FILE_A: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><l>a one</l><l>a two</l></body></text></TEI>"#;
const FILE_B: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><l>b one</l></body></text></TEI>"#;

struct Fixture {
    _tmp: TempDir,
    db: IrDb,
    view: ViewId,
    sf_a: datei_store_build::ir::types::SourceFileId,
    sf_b: datei_store_build::ir::types::SourceFileId,
    chunk_root: datei_store_build::ir::types::NodeId,
}

fn seed() -> Fixture {
    let tmp = TempDir::new().expect("tempdir");
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).expect("open");
    let sf_a = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("a.xml").unwrap(),
            "a.xml",
            ViewFileKind::Tei,
        )
        .expect("register a");
    db.load_source_file(sf_a, FILE_A, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load a");
    let sf_b = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("b.xml").unwrap(),
            "b.xml",
            ViewFileKind::Tei,
        )
        .expect("register b");
    db.load_source_file(sf_b, FILE_B, &datei_store_build::odd::conflict::ConflictMap::default())
        .expect("load b");
    let view = db.ensure_view("v").expect("view");
    db.bind_view_file(view, sf_a, ViewFileKind::Tei, 0).expect("bind a");
    db.bind_view_file(view, sf_b, ViewFileKind::Tei, 1).expect("bind b");
    db.rebuild_route_map(view).expect("route");
    db.materialise_layer_b_identity(view).expect("layer b");

    // A chunk root to pass to resolve_scope; with restrict_to_current_chunk
    // = false it does not clamp, so any bound root works.
    let chunk_root = db
        .with_lifecycle_tx(|tx| {
            let chunks = datei_store_build::ir::route::list_route_map_ordered(tx.conn(), view)?;
            Ok(chunks.first().map(|c| c.root_node_id).expect("a chunk"))
        })
        .expect("chunk root");

    Fixture { _tmp: tmp, db, view, sf_a, sf_b, chunk_root }
}

/// The distinct set of source files the resolved scope covers.
fn scoped_files(f: &mut Fixture, selection: &DtFileSelection) -> Vec<datei_store_build::ir::types::SourceFileId> {
    let ranges =
        f.db.with_lifecycle_tx(|tx| resolve_scope(tx.conn(), f.view, Some(f.chunk_root), selection, None, false))
            .expect("resolve");
    let mut files: Vec<_> = ranges.into_iter().map(|r| r.source_file_id).collect();
    files.sort_by_key(|s| s.0);
    files.dedup();
    files
}

#[test]
fn all_covers_every_bound_tei_file() {
    let mut f = seed();
    let (a, b) = (f.sf_a, f.sf_b);
    assert_eq!(scoped_files(&mut f, &DtFileSelection::All), vec![a, b]);
}

#[test]
fn none_covers_no_files() {
    let mut f = seed();
    assert!(
        scoped_files(&mut f, &DtFileSelection::None).is_empty(),
        "None must resolve to no scope ranges"
    );
}

#[test]
fn ids_covers_only_the_named_subset() {
    let mut f = seed();
    let b = f.sf_b;
    assert_eq!(scoped_files(&mut f, &DtFileSelection::Ids(vec![b])), vec![b]);
}

/// `All` tracks bindings, not a snapshot: it is defined against the view's
/// *current* bound files, so the encoding never freezes an id list.
#[test]
fn all_is_not_a_snapshot_of_ids() {
    // A subset naming exactly today's files is Ids, which is a different
    // value from All — the distinction the tagged encoding preserves.
    let all = DtFileSelection::All.to_json();
    let ids = DtFileSelection::Ids(vec![
        datei_store_build::ir::types::SourceFileId(1),
        datei_store_build::ir::types::SourceFileId(2),
    ])
    .to_json();
    assert_ne!(all, ids, "All and an all-listing subset must not serialise alike");
}
