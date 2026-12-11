//! The image reads in `src/ir/image_query.rs` must search `image_anchor`
//! through its range index and never read `nodes`, over milestone ranges
//! (disjoint, in order) and nested element ranges alike, and a unit's
//! ranges must walk the view's order index to the unit at a position.
//! Each statement here is the reader's SQL; a source guard asserts the
//! reader still carries the same text.

use rusqlite::Connection;

const INDEX: &str = "idx_image_anchor_range";

const SELECT: &str = "SELECT i.id, a.role, i.service_url, i.full_url, i.permalink, \
            COALESCE(i.label, a.label), s.label, s.licence, a.governs_from, m.name, a.ordinal, \
            a.governs_to, i.route_key, a.number \
     FROM image_anchor a INDEXED BY idx_image_anchor_range \
     JOIN image i ON i.id = a.image_id \
     JOIN image_map m ON m.id = i.map_id \
     JOIN image_map_source s ON s.map_id = i.map_id AND s.name = i.source";

const OVERLAP: &str = "WHERE a.source_file_id = ?1 AND a.governs_from <= ?3 AND a.governs_to >= ?2 \
           AND a.stream_root IS NULL \
         ORDER BY a.governs_from, m.name, a.ordinal";

const SPAN: &str = "WHERE a.source_file_id = ?1 AND a.governs_from <= ?3 AND a.governs_to >= ?2 \
         ORDER BY a.governs_from, m.name, a.ordinal";

const CHUNK_AT: &str = "SELECT n.source_file_id, n.doc_order, rm.doc_order_end \
                     FROM chunk_orders co \
                     JOIN route_map rm ON rm.view_id = co.view_id AND rm.root_node_id = co.root_node_id \
                     JOIN nodes n ON n.id = co.root_node_id \
                     WHERE co.view_id = ?1 ORDER BY co.order_index LIMIT 1 OFFSET ?2";

const WINDOW_AT: &str = "SELECT window_id FROM driven_window WHERE view_id = ?1 \
                     ORDER BY window_idx, window_id LIMIT 1 OFFSET ?2";

/// A read model holding one file's milestone anchors (100 disjoint pages)
/// and element anchors nested three deep in each page, with statistics.
fn conn() -> (tempfile::NamedTempFile, Connection) {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    let db = datei_store::ir::IrDb::open(tmp.path()).unwrap();
    db.close().unwrap();
    let conn = Connection::open(tmp.path()).unwrap();
    conn.execute_batch(
        "INSERT INTO source_files (id, original_path, storage_path, category, registered) \
             VALUES (1, 'a.xml', 'a.xml', 'tei', 1); \
         INSERT INTO image_map (id, name, original_path, content_hash) VALUES (1, 'm', 'm.toml', 'h'); \
         INSERT INTO image_map_source (map_id, source_idx, name, kind, iiif_version, template) \
             VALUES (1, 0, 's', 'iiif_image', 3, 'https://iiif.invalid/{key}');",
    )
    .unwrap();
    let mut id = 0;
    for page in 0..100i64 {
        let start = page * 100;
        let ranges = [
            (start, start + 99),
            (start + 10, start + 90),
            (start + 20, start + 80),
            (start + 30, start + 70),
        ];
        for (from, to) in ranges {
            id += 1;
            conn.execute(
                "INSERT INTO nodes (id, source_file_id, ordinal, doc_order, subtree_end, kind, element_name) \
                 VALUES (?1, 1, ?1, ?2, ?3, 'element', 'x')",
                rusqlite::params![id, from, to],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO image (id, map_id, source, key, value, service_url, full_url, route_key) \
                 VALUES (?1, 1, 's', ?1, '', 'https://iiif.invalid/k', 'https://iiif.invalid/k/full/max/0/default.jpg', ?1)",
                rusqlite::params![id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO image_anchor (node_id, image_id, role, source_file_id, ordinal, governs_from, governs_to) \
                 VALUES (?1, ?1, 'facsimile', 1, 0, ?2, ?3)",
                rusqlite::params![id, from, to],
            )
            .unwrap();
        }
    }
    conn.execute_batch("ANALYZE").unwrap();
    (tmp, conn)
}

fn plan(conn: &Connection, sql: &str, args: &[i64]) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| r.get::<_, String>(3))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

fn assert_searches_the_range_index(steps: &[String]) {
    assert!(
        steps.iter().any(|s| s.starts_with("SEARCH a USING") && s.contains(INDEX)),
        "must SEARCH image_anchor via {INDEX}: {steps:?}"
    );
    assert!(!steps.iter().any(|s| s.starts_with("SCAN")), "must scan nothing: {steps:?}");
    assert!(!steps.iter().any(|s| s.contains("nodes")), "must not read nodes: {steps:?}");
}

#[test]
fn overlap_searches_the_range_index() {
    let (_tmp, conn) = conn();
    assert_searches_the_range_index(&plan(&conn, &format!("{SELECT} {OVERLAP}"), &[1, 1000, 1500]));
}

#[test]
fn span_of_nodes_searches_the_range_index() {
    let (_tmp, conn) = conn();
    assert_searches_the_range_index(&plan(&conn, &format!("{SELECT} {SPAN}"), &[1, 1000, 1500]));
}

#[test]
fn a_unit_is_found_by_walking_the_order_index() {
    let (_tmp, conn) = conn();
    for (sql, index) in [
        (CHUNK_AT, "idx_chunk_orders_order"),
        (WINDOW_AT, "idx_driven_window_order"),
    ] {
        let steps = plan(&conn, sql, &[1, 3]);
        assert!(
            steps[0].starts_with("SEARCH") && steps[0].contains(index),
            "must SEARCH through {index} first: {steps:?}"
        );
        assert!(
            steps
                .iter()
                .all(|s| s.starts_with("SEARCH") || s.contains("TEMP B-TREE FOR LAST TERM")),
            "every other step a keyed SEARCH: {steps:?}"
        );
    }
}

#[test]
fn the_readers_carry_the_statements_checked_here() {
    let src = datei_core_testing::engine_source::read("src/ir/image_query.rs");
    let flat = src.replace("\\\n", "");
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let flat = squash(&flat);
    for sql in [SELECT, OVERLAP, SPAN, CHUNK_AT, WINDOW_AT] {
        let needle = squash(sql);
        assert!(flat.contains(&needle), "reader SQL drifted: {needle}");
    }
}
