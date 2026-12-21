//! The writes of `ir/chunk_labels`; its reads are `datei_store`'s.

pub use datei_store::ir::chunk_labels::*;
use rusqlite::Connection;

use super::error::IrError;
use super::types::{NodeId, ViewId};

/// Upsert a label for a chunk, keyed by its root node.
///
/// Inserts the row when absent; on conflict updates the `label`
/// unconditionally. There is no provenance guard: every writer of
/// this table is trusted. Existing rows change through repopulation
/// (`pipeline::repopulate_layer_b`), an edit to a chunk's label, or a bulk
/// import (`unit_transfer::import`).
///
/// Runs inside whichever transaction `conn` is currently inside.
pub fn upsert_label(conn: &Connection, view_id: ViewId, root_node_id: NodeId, label: &str) -> Result<(), IrError> {
    conn.execute(
        "INSERT INTO chunk_labels (view_id, root_node_id, label) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(view_id, root_node_id) DO UPDATE SET label = excluded.label",
        rusqlite::params![view_id.0, root_node_id.0, label],
    )?;
    Ok(())
}

/// Delete label rows whose `root_node_id` is no longer a chunk root
/// in this view.
///
/// `live_root_ids` is the set of root node ids for the view's
/// current chunks. Every row not in that set is deleted — uniform,
/// no provenance branching.
pub fn prune_orphans(conn: &Connection, view_id: ViewId, live_root_ids: &[i64]) -> Result<(), IrError> {
    if live_root_ids.is_empty() {
        conn.execute("DELETE FROM chunk_labels WHERE view_id = ?1", rusqlite::params![view_id.0])?;
        return Ok(());
    }
    let placeholders = std::iter::repeat_n("?", live_root_ids.len()).collect::<Vec<_>>().join(",");
    let sql = format!(
        "DELETE FROM chunk_labels \
         WHERE view_id = ?1 \
           AND root_node_id NOT IN ({placeholders})"
    );
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::with_capacity(live_root_ids.len() + 1);
    params.push(Box::new(view_id.0));
    for id in live_root_ids {
        params.push(Box::new(*id));
    }
    let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|b| b.as_ref()).collect();
    conn.execute(&sql, param_refs.as_slice())?;
    Ok(())
}

/// Delete every `chunk_labels` row for a view.
///
/// Called by `pipeline::repopulate_layer_b` as the first step of
/// the destructive repopulation transaction. Not called anywhere
/// else — repopulation is the only path that wipes.
pub fn wipe_for_view(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    conn.execute("DELETE FROM chunk_labels WHERE view_id = ?1", rusqlite::params![view_id.0])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::schema::init_schema;

    fn setup() -> Connection {
        let mut conn = Connection::open_in_memory().expect("open in-memory");
        init_schema(&mut conn).expect("init schema");
        conn.execute_batch(
            "INSERT INTO views (id, name, label) VALUES (1, 'v', 'V');\n\
             INSERT INTO source_files (id, original_path, storage_path, category, registered) \
               VALUES (1, 'a.xml', 'a.xml', 'tei', 1);\n\
             INSERT INTO nodes (id, source_file_id, parent_id, ordinal, doc_order, \
               subtree_end, kind, element_name) \
               VALUES (10, 1, NULL, 0, 0, 5, 'element', 'pb');\n\
             INSERT INTO nodes (id, source_file_id, parent_id, ordinal, doc_order, \
               subtree_end, kind, element_name) \
               VALUES (11, 1, NULL, 1, 6, 9, 'element', 'pb');",
        )
        .expect("seed rows");
        conn
    }

    #[test]
    fn upsert_label_inserts_then_overwrites() {
        let conn = setup();
        upsert_label(&conn, ViewId(1), NodeId(10), "Page 1").unwrap();
        assert_eq!(read_for_view(&conn, ViewId(1)).unwrap().get(&10).unwrap(), "Page 1");
        upsert_label(&conn, ViewId(1), NodeId(10), "Page one").unwrap();
        assert_eq!(read_for_view(&conn, ViewId(1)).unwrap().get(&10).unwrap(), "Page one");
    }

    #[test]
    fn prune_orphans_removes_rows_not_in_live_set() {
        let conn = setup();
        upsert_label(&conn, ViewId(1), NodeId(10), "keep").unwrap();
        upsert_label(&conn, ViewId(1), NodeId(11), "drop").unwrap();
        prune_orphans(&conn, ViewId(1), &[10]).unwrap();
        let m = read_for_view(&conn, ViewId(1)).unwrap();
        assert!(m.contains_key(&10), "live row kept");
        assert!(!m.contains_key(&11), "orphan row pruned");
    }

    #[test]
    fn prune_orphans_with_no_live_roots_drops_all() {
        let conn = setup();
        upsert_label(&conn, ViewId(1), NodeId(10), "a").unwrap();
        upsert_label(&conn, ViewId(1), NodeId(11), "b").unwrap();
        prune_orphans(&conn, ViewId(1), &[]).unwrap();
        let m = read_for_view(&conn, ViewId(1)).unwrap();
        assert!(m.is_empty(), "all rows dropped when no live roots");
    }

    #[test]
    fn wipe_for_view_clears_all_rows_for_view() {
        let conn = setup();
        upsert_label(&conn, ViewId(1), NodeId(10), "a").unwrap();
        upsert_label(&conn, ViewId(1), NodeId(11), "b").unwrap();
        wipe_for_view(&conn, ViewId(1)).unwrap();
        let m = read_for_view(&conn, ViewId(1)).unwrap();
        assert!(m.is_empty(), "wipe clears all rows for view");
    }
}
