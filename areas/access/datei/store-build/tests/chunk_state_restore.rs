//! Chunk labels and order across a backup and restore.
//!
//! Layer B is derived, and the restore's derived rebuild regenerates it
//! from the presets. What the operator relabelled or reordered is an
//! edit no preset reproduces, so the configuration document carries
//! every chunk's label and order, keyed by its root's file and durable
//! id, and `pipeline::reapply_chunk_state` writes them back after the
//! rebuild.

use datei_store_build::ir::config_doc::{self, ConfigDoc};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, ViewId};
use tempfile::TempDir;

const PROJECT_ID: &str = "demo";

const BOOK: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<div type="book">
  <div type="chapter" xml:id="c1" n="1"><p>one</p></div>
  <div type="chapter" xml:id="c2" n="2"><p>two</p></div>
  <div type="chapter" xml:id="c3" n="3"><p>three</p></div>
  <div type="chapter" xml:id="c4" n="4"><p>four</p></div>
</div>
</body></text></TEI>"##;

struct Fixture {
    db: IrDb,
    view: ViewId,
    _dir: TempDir,
}

/// A container view over four chapters, its Layer B materialised.
fn fixture() -> Fixture {
    let dir = TempDir::new().unwrap();
    let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("book.xml").unwrap(),
            "book.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, BOOK, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    let view = db.ensure_view("Chapters").unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set(tx, view, &ViewConfigKey::ViewChunking, &"container".to_string())?;
        view_config::set(tx, view, &ViewConfigKey::ContainerElement, &"div".to_string())?;
        view_config::set(
            tx,
            view,
            &ViewConfigKey::ContainerFilterJson,
            &r#"[{"op":"eq","attr":"type","value":"chapter"}]"#.to_string(),
        )?;
        datei_store_build::ir::page_setup::seed_default(tx.conn(), view)
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    Fixture { db, view, _dir: dir }
}

impl Fixture {
    /// `(label, order_index)` per chunk, in the view's order.
    fn chunks(&self) -> Vec<(String, i64)> {
        self.db
            .list_chunks_for_tab(self.view)
            .unwrap()
            .into_iter()
            .map(|r| (r.label, r.order_index))
            .collect()
    }

    /// The chunk root ids, in route-map order.
    fn roots(&self) -> Vec<datei_store_build::ir::NodeId> {
        self.db
            .list_route_map(self.view)
            .unwrap()
            .into_iter()
            .map(|c| c.root_node_id)
            .collect()
    }

    fn export(&mut self) -> ConfigDoc {
        self.db
            .with_lifecycle_tx(|tx| config_doc::export_config(tx.conn(), PROJECT_ID))
            .unwrap()
    }

    /// Apply, rebuild and reapply in one transaction, as restoring a configuration does.
    fn restore(&mut self, doc: &ConfigDoc) -> datei_store_build::pipeline::ChunkStateReport {
        self.db
            .with_lifecycle_tx(|tx| {
                config_doc::apply_config(tx, PROJECT_ID, doc)?;
                datei_store_build::pipeline::rebuild_project_derived(tx)?;
                datei_store_build::pipeline::reapply_chunk_state(tx, doc)
            })
            .unwrap()
    }
}

/// Relabel three chunks and move the last one first; the restore gives
/// back exactly that.
fn edit(f: &mut Fixture) {
    let roots = f.roots();
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        use datei_store_build::ir::{chunk_labels, chunk_orders};
        chunk_labels::upsert_label(conn, view, roots[0], "Genesis")?;
        chunk_labels::upsert_label(conn, view, roots[1], "Exodus")?;
        chunk_labels::upsert_label(conn, view, roots[3], "Prologue")?;
        for (root, order) in [(roots[3], 0), (roots[0], 1), (roots[1], 2), (roots[2], 3)] {
            chunk_orders::upsert_order(conn, view, root, order)?;
        }
        Ok::<(), IrError>(())
    })
    .unwrap();
}

#[test]
fn relabelled_and_reordered_chunks_survive_a_restore() {
    let mut f = fixture();
    edit(&mut f);
    let before = f.chunks();
    assert_eq!(before[0].0, "Prologue", "the edit is the premise");

    let doc = f.export();
    let report = f.restore(&doc);

    assert_eq!(report.applied, 4);
    assert_eq!(report.dropped, 0);
    assert_eq!(f.chunks(), before, "labels and order as the operator left them");
}

#[test]
fn the_document_carries_the_chunks_through_toml() {
    let mut f = fixture();
    edit(&mut f);
    let text = toml::to_string(&f.export()).unwrap();
    assert!(text.contains("Prologue"), "{text}");
    let doc: ConfigDoc = toml::from_str(&text).unwrap();
    assert_eq!(doc.views[0].chunks.len(), 4);
}

/// A chunk whose root is gone is dropped and counted, and the order of
/// the rest stays dense.
#[test]
fn a_vanished_chunk_is_dropped_counted_and_the_order_stays_dense() {
    let mut f = fixture();
    edit(&mut f);
    let mut doc = f.export();
    let gone = doc.views[0]
        .chunks
        .iter_mut()
        .find(|c| c.label.as_deref() == Some("Exodus"))
        .unwrap();
    gone.durable_id = "no-such-node".into();

    let report = f.restore(&doc);

    assert_eq!((report.applied, report.dropped), (3, 1));
    let chunks = f.chunks();
    assert_eq!(
        chunks.iter().map(|(_, o)| *o).collect::<Vec<_>>(),
        [0, 1, 2, 3],
        "the order is a dense sequence: {chunks:?}"
    );
    assert!(
        !chunks.iter().any(|(l, _)| l == "Exodus"),
        "the dropped entry's label is not reapplied: {chunks:?}"
    );
}

/// A view kind this build does not know is refused on restore.
#[test]
fn an_unknown_kind_or_chunking_in_a_document_is_refused() {
    for (key, value) in [
        ("view.display_unit_kind", "file_elsewhere"),
        ("view.chunking", "per_chapter"),
    ] {
        let mut f = fixture();
        let mut doc = f.export();
        let entry = doc.views[0]
            .config
            .iter_mut()
            .find(|e| e.key == key)
            .unwrap_or_else(|| panic!("the document carries {key}"));
        entry.value = value.into();
        let refused = f.db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc));
        assert!(
            matches!(refused, Err(IrError::InvalidConfig(_))),
            "{key} = {value} must be refused, got {refused:?}"
        );
    }
}

/// A `file_driven` view restores without the chunking the insert writes
/// by default: the document's rows replace the defaults.
#[test]
fn a_file_driven_view_restores_without_a_chunking() {
    let mut f = fixture();
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        view_config::set(tx, view, &ViewConfigKey::ViewDisplayUnitKind, &"file_driven".to_string())?;
        view_config::delete(tx, view, &ViewConfigKey::ViewChunking)?;
        view_config::delete(tx, view, &ViewConfigKey::ContainerElement)?;
        view_config::delete(tx, view, &ViewConfigKey::ContainerFilterJson)?;
        // A `file_driven` view has no chunks, so no Layer B to carry.
        tx.conn().execute("DELETE FROM chunk_orders WHERE view_id = ?1", [view.0])?;
        tx.conn().execute("DELETE FROM chunk_labels WHERE view_id = ?1", [view.0])?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    let doc = f.export();
    f.db.with_lifecycle_tx(|tx| config_doc::apply_config(tx, PROJECT_ID, &doc))
        .unwrap();
    let chunking: Option<String> =
        f.db.with_lifecycle_tx(|tx| view_config::get(tx.conn(), view, &ViewConfigKey::ViewChunking))
            .unwrap();
    assert_eq!(chunking, None);
}
