//! The writes of `ir/presence`; its reads are `datei_store`'s.

pub use datei_store::ir::presence::*;

#[cfg(test)]
mod tests {
    use rusqlite::Connection;
    use tempfile::NamedTempFile;

    use super::*;
    use crate::ir::db::IrDb;
    use crate::ir::query::RenderNode;
    use crate::ir::types::{NodeId, SourceFileId};
    use crate::ir::view_files::ViewFileKind;
    use crate::ir::writes::*;

    const TEI: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><div><head><pb n="2"/>Poem B</head><p>b1</p></div></body></text></TEI>"#;

    fn seed() -> (NamedTempFile, IrDb, SourceFileId) {
        let tmp = NamedTempFile::new().unwrap();
        let mut db = IrDb::open(tmp.path()).unwrap();
        let sf = db
            .register_source_file(&crate::files::LogicalPath::new("a.xml").unwrap(), "a.xml", ViewFileKind::Tei)
            .unwrap();
        db.load_source_file(sf, TEI, &crate::odd::conflict::ConflictMap::default())
            .unwrap();
        (tmp, db, sf)
    }

    /// `(id, doc_order)` of the first node of `sf` named `name`.
    fn element(conn: &Connection, sf: SourceFileId, name: &str) -> (NodeId, i64) {
        conn.query_row(
            "SELECT id, doc_order FROM nodes WHERE source_file_id = ?1 AND element_name = ?2 \
             ORDER BY doc_order LIMIT 1",
            rusqlite::params![sf.0, name],
            |r| Ok((NodeId(r.get(0)?), r.get(1)?)),
        )
        .unwrap()
    }

    /// `doc_order` of the first leaf of `sf` after `after` that is not an element.
    fn text_after(conn: &Connection, sf: SourceFileId, after: i64) -> i64 {
        conn.query_row(
            "SELECT doc_order FROM nodes WHERE source_file_id = ?1 AND doc_order > ?2 \
               AND element_name IS NULL ORDER BY doc_order LIMIT 1",
            rusqlite::params![sf.0, after],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn first_leaves_land_inside_the_subtree() {
        let (_tmp, db, sf) = seed();
        let conn = db.conn();
        let (div, div_o) = element(conn, sf, "div");
        let (head, head_o) = element(conn, sf, "head");
        let (p, p_o) = element(conn, sf, "p");
        let (_, pb_o) = element(conn, sf, "pb");

        let got = first_leaves(conn, &[(div, sf, div_o), (head, sf, head_o), (p, sf, p_o)]).unwrap();

        assert_eq!(got[&div], pb_o);
        assert_eq!(got[&head], pb_o);
        assert_eq!(got[&p], text_after(conn, sf, p_o));
    }

    #[test]
    fn mask_marks_elements_without_a_leaf_in_range_absent() {
        let (_tmp, db, sf) = seed();
        let conn = db.conn();
        let (head, head_o) = element(conn, sf, "head");
        let (_, p_o) = element(conn, sf, "p");
        let (_, pb_o) = element(conn, sf, "pb");

        // [head .. p]: head holds pb and its text, p's text lies outside.
        let nodes = crate::ir::query::fetch_range_nodes(conn, head, p_o).unwrap();
        let mask = presence_mask(&nodes);
        let present: Vec<(i64, bool)> = nodes.iter().zip(&mask).map(|(n, m)| (n.doc_order, *m)).collect();
        assert!(present.contains(&(head_o, true)));
        assert!(present.contains(&(pb_o, true)));
        assert!(present.contains(&(p_o, false)), "{present:?}");
    }

    fn node(doc_order: i64, subtree_end: i64) -> RenderNode {
        RenderNode {
            id: NodeId(doc_order),
            doc_order,
            subtree_end,
            kind: if subtree_end == doc_order {
                crate::ir::types::NodeKind::Text
            } else {
                crate::ir::types::NodeKind::Element
            },
            element_name: None,
            xml_id: None,
            text_value: None,
            namespace: None,
            durable_id: None,
            ws_before: crate::ir::types::Gap::None,
            ws_trailing: crate::ir::types::Gap::None,
        }
    }

    #[test]
    #[allow(clippy::type_complexity)]
    fn mask_over_hand_built_rows() {
        // Each case: rows as (doc_order, subtree_end) and the expected mask.
        let cases: &[(&[(i64, i64)], &[bool])] = &[
            // div's first leaf (4) comes after the absent nested p(1..3),
            // whose content lies past the range.
            (&[(0, 5), (1, 3), (4, 4)], &[true, false, true]),
            // an empty element is a leaf
            (&[(0, 2), (1, 1), (2, 2)], &[true, true, true]),
            // trailing shell: p(2..4) starts in range, all its content after
            (&[(0, 0), (1, 1), (2, 4)], &[true, true, false]),
        ];
        for (rows, expected) in cases {
            let nodes: Vec<RenderNode> = rows.iter().map(|(o, e)| node(*o, *e)).collect();
            assert_eq!(presence_mask(&nodes), *expected, "{rows:?}");
        }
    }

    #[test]
    fn empty_nodes_have_an_empty_mask() {
        assert!(presence_mask(&[]).is_empty());
    }

    #[test]
    fn empty_targets_return_an_empty_map() {
        let (_tmp, db, _sf) = seed();
        assert!(first_leaves(db.conn(), &[]).unwrap().is_empty());
    }

    #[test]
    fn query_plan_uses_the_doc_order_index() {
        let (_tmp, db, sf) = seed();
        let json = format!("[[1,{},1]]", sf.0);
        let mut stmt = db.conn().prepare(&format!("EXPLAIN QUERY PLAN {FIRST_LEAVES_SQL}")).unwrap();
        let plan: Vec<String> = stmt
            .query_map([json], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(plan.iter().any(|l| l.contains("idx_nodes_source_doc_order")), "{plan:?}");
    }
}
