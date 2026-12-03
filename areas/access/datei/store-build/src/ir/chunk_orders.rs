//! The writes of `ir/chunk_orders`; its reads are `datei_store`'s.

pub use datei_store::ir::chunk_orders::*;
use rusqlite::Connection;

use super::error::IrError;
use super::types::{NodeId, ViewId};

/// Upsert a chunk's `order_index`, keyed by its root node.
///
/// Inserts the row when absent; on conflict updates the
/// `order_index` unconditionally. Used by materialisation (many rows
/// in one transaction), the Chunks tab's ▲/▼ swap endpoint (two
/// rows), and `unit_transfer::import`. Runs inside whichever
/// transaction `conn` is currently inside.
pub fn upsert_order(conn: &Connection, view_id: ViewId, root_node_id: NodeId, order_index: i64) -> Result<(), IrError> {
    conn.execute(
        "INSERT INTO chunk_orders (view_id, root_node_id, order_index) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT(view_id, root_node_id) DO UPDATE SET order_index = excluded.order_index",
        rusqlite::params![view_id.0, root_node_id.0, order_index],
    )?;
    Ok(())
}

/// Delete rows whose `root_node_id` is not a chunk root in this
/// view. Uniform, no provenance branching.
pub fn prune_orphans(conn: &Connection, view_id: ViewId, live_root_ids: &[i64]) -> Result<(), IrError> {
    if live_root_ids.is_empty() {
        conn.execute("DELETE FROM chunk_orders WHERE view_id = ?1", rusqlite::params![view_id.0])?;
        return Ok(());
    }
    let placeholders = std::iter::repeat_n("?", live_root_ids.len()).collect::<Vec<_>>().join(",");
    let sql = format!(
        "DELETE FROM chunk_orders \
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

/// Delete every `chunk_orders` row for a view.
///
/// Called by `pipeline::repopulate_layer_b` as the first step of
/// the destructive repopulation transaction. Not called anywhere
/// else — repopulation is the only path that wipes.
pub fn wipe_for_view(conn: &Connection, view_id: ViewId) -> Result<(), IrError> {
    conn.execute("DELETE FROM chunk_orders WHERE view_id = ?1", rusqlite::params![view_id.0])?;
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
               VALUES (11, 1, NULL, 1, 6, 9, 'element', 'pb');\n\
             INSERT INTO nodes (id, source_file_id, parent_id, ordinal, doc_order, \
               subtree_end, kind, element_name) \
               VALUES (12, 1, NULL, 2, 10, 13, 'element', 'pb');",
        )
        .expect("seed rows");
        conn
    }

    #[test]
    fn upsert_order_inserts_then_overwrites() {
        let conn = setup();
        upsert_order(&conn, ViewId(1), NodeId(10), 0).unwrap();
        assert_eq!(read_for_view(&conn, ViewId(1)).unwrap().get(&10), Some(&0));
        upsert_order(&conn, ViewId(1), NodeId(10), 5).unwrap();
        assert_eq!(read_for_view(&conn, ViewId(1)).unwrap().get(&10), Some(&5));
    }

    #[test]
    fn prune_orphans_removes_rows_not_in_live_set() {
        let conn = setup();
        upsert_order(&conn, ViewId(1), NodeId(10), 0).unwrap();
        upsert_order(&conn, ViewId(1), NodeId(11), 1).unwrap();
        upsert_order(&conn, ViewId(1), NodeId(12), 2).unwrap();
        prune_orphans(&conn, ViewId(1), &[10, 12]).unwrap();
        let m = read_for_view(&conn, ViewId(1)).unwrap();
        assert!(m.contains_key(&10));
        assert!(!m.contains_key(&11), "orphan row pruned");
        assert!(m.contains_key(&12));
    }

    #[test]
    fn prune_orphans_with_no_live_roots_drops_all() {
        let conn = setup();
        upsert_order(&conn, ViewId(1), NodeId(10), 0).unwrap();
        upsert_order(&conn, ViewId(1), NodeId(11), 1).unwrap();
        prune_orphans(&conn, ViewId(1), &[]).unwrap();
        assert!(read_for_view(&conn, ViewId(1)).unwrap().is_empty());
    }

    #[test]
    fn wipe_for_view_clears_all_rows_for_view() {
        let conn = setup();
        upsert_order(&conn, ViewId(1), NodeId(10), 0).unwrap();
        upsert_order(&conn, ViewId(1), NodeId(11), 1).unwrap();
        wipe_for_view(&conn, ViewId(1)).unwrap();
        assert!(read_for_view(&conn, ViewId(1)).unwrap().is_empty());
    }

    #[test]
    fn max_order_index_returns_none_when_empty() {
        let conn = setup();
        assert_eq!(max_order_index_for_view(&conn, ViewId(1)).unwrap(), None);
    }

    #[test]
    fn max_order_index_returns_highest_value() {
        let conn = setup();
        upsert_order(&conn, ViewId(1), NodeId(10), 0).unwrap();
        upsert_order(&conn, ViewId(1), NodeId(11), 7).unwrap();
        upsert_order(&conn, ViewId(1), NodeId(12), 3).unwrap();
        assert_eq!(max_order_index_for_view(&conn, ViewId(1)).unwrap(), Some(7));
    }
}
