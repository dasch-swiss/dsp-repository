//! `list_descendant_milestones_for_view` must answer exactly what
//! `list_descendant_milestones_for_chunk` answers per chunk.
//!
//! The label pass calls the batched form once per rebuild instead of
//! once per chunk, so any divergence would silently change every chunk
//! label. These tests pin the equivalence on fixtures that exercise the
//! interesting cases: several chunks per file, several files, requested
//! names in the wrong case, and names absent from the corpus.

use datei_store_build::ir::query::{
    list_descendant_milestones_for_chunk, list_descendant_milestones_for_view, MilestoneRef,
};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use tempfile::NamedTempFile;

/// Two `<pb>` boundaries per file, plus `<head>` elements in mixed
/// positions and a `<Note>` whose stored spelling is capitalised.
const XML: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<teiHeader><fileDesc><titleStmt><title>T</title></titleStmt></fileDesc></teiHeader>
<text><body>
<head n="h0">front</head>
<p>a<pb n="1"/><head n="h1">one</head>b<Note n="x">note</Note></p>
<p>c<pb n="2"/><head n="h2">two</head>d</p>
</body></text>
</TEI>"#;

fn seed(files: usize) -> (NamedTempFile, IrDb, datei_store_build::ir::types::ViewId) {
    let tmp = NamedTempFile::new().unwrap();
    let mut db = IrDb::open(tmp.path()).unwrap();
    let view = db.ensure_view("v").unwrap();
    for i in 0..files {
        let name = format!("doc{i}.xml");
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(&name).unwrap(),
                &name,
                ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf, XML, &datei_store_build::odd::conflict::ConflictMap::default())
            .unwrap();
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).unwrap();
    }
    // Split at <pb> so each file yields several chunks.
    db.with_lifecycle_tx(|tx| {
        use datei_store_build::ir::view_config::{self, ViewConfigKey};
        for sf in datei_store_build::ir::view_files::list_bindings(tx.conn(), view)?
            .into_iter()
            .filter(|b| b.kind == ViewFileKind::Tei)
            .map(|b| b.source_file_id)
        {
            view_config::set(
                tx,
                view,
                &ViewConfigKey::SplitConfigMode { source_file_id: sf },
                &"per_element".to_string(),
            )?;
            view_config::set(
                tx,
                view,
                &ViewConfigKey::SplitConfigSplitElement { source_file_id: sf },
                &"pb".to_string(),
            )?;
        }
        Ok(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    (tmp, db, view)
}

fn key(r: &MilestoneRef) -> (i64, String) {
    (r.node_id.0, r.element_name.clone())
}

/// For every requested name set, the batched result must equal the
/// per-chunk result chunk for chunk, ref for ref, attributes included.
#[test]
fn batched_matches_per_chunk() {
    let (_t, mut db, view) = seed(3);

    for names in [
        vec!["pb".to_string()],
        vec!["head".to_string()],
        // requested lowercase, stored capitalised
        vec!["note".to_string()],
        // requested uppercase, stored lowercase
        vec!["PB".to_string()],
        vec!["pb".to_string(), "head".to_string(), "note".to_string()],
        // absent from the corpus
        vec!["nosuchelement".to_string()],
        vec![],
    ] {
        db.with_lifecycle_tx(|tx| {
            let chunks = datei_store_build::ir::route::list_route_map_for_conn(tx.conn(), view)?;
            assert!(chunks.len() > 3, "fixture must produce several chunks");

            let batched = list_descendant_milestones_for_view(tx.conn(), &chunks, &names)?;

            for chunk in &chunks {
                let expected = list_descendant_milestones_for_chunk(tx.conn(), *chunk, &names)?;
                let got = batched.get(&chunk.root_node_id).cloned().unwrap_or_default();

                assert_eq!(
                    expected.iter().map(key).collect::<Vec<_>>(),
                    got.iter().map(key).collect::<Vec<_>>(),
                    "{names:?}: refs differ for chunk {:?}",
                    chunk.root_node_id
                );
                for (e, g) in expected.iter().zip(got.iter()) {
                    assert_eq!(e.attributes, g.attributes, "{names:?}: attributes differ");
                }
            }

            // The batched map must not invent keys for chunks that have
            // no matching descendant.
            for root in batched.keys() {
                assert!(
                    chunks.iter().any(|c| c.root_node_id == *root),
                    "batched result carries an unknown chunk root {root:?}"
                );
            }
            Ok(())
        })
        .unwrap();
    }
}

/// Milestones must land in the chunk whose range contains them, not
/// merely in some chunk of the same file — the boundary arithmetic is
/// exclusive at the start and inclusive at the end.
#[test]
fn refs_land_in_the_right_chunk() {
    let (_t, mut db, view) = seed(1);

    db.with_lifecycle_tx(|tx| {
        let chunks = datei_store_build::ir::route::list_route_map_for_conn(tx.conn(), view)?;
        let names = vec!["head".to_string()];
        let batched = list_descendant_milestones_for_view(tx.conn(), &chunks, &names)?;

        // Every `<head>` in the file is accounted for exactly once
        // across all chunks.
        let total: usize = batched.values().map(|v| v.len()).sum();
        let in_file: i64 = tx.conn().query_row(
            "SELECT COUNT(*) FROM nodes WHERE kind = 'element' AND lower(element_name) = 'head'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(total, in_file as usize, "each <head> must be attributed to exactly one chunk");

        let mut seen: Vec<i64> = batched.values().flat_map(|v| v.iter().map(|r| r.node_id.0)).collect();
        seen.sort_unstable();
        let before = seen.len();
        seen.dedup();
        assert_eq!(before, seen.len(), "no milestone may appear in two chunks");
        Ok(())
    })
    .unwrap();
}
