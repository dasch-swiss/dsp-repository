//! The writes of `ir/cross_view`; its reads are `datei_store`'s.

pub use datei_store::ir::cross_view::*;

#[cfg(test)]
mod tests {
    use tempfile::NamedTempFile;

    use super::*;
    use crate::ir::db::IrDb;
    use crate::ir::types::ViewId;
    use crate::ir::writes::*;

    const FIXTURE_A: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p xml:id="alpha">first file</p>
<p xml:id="beta">second para</p>
</body></text></TEI>"#;

    const FIXTURE_B: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body>
<p xml:id="gamma">only in file B</p>
</body></text></TEI>"#;

    /// Helper: spin up an IrDb with two source files A and B, one
    /// view containing both, PerFile split rule (so each file maps to
    /// its own chunk). Returns the open IrDb plus the file source ids
    /// for caller-side identity checks.
    fn seed_two_file_db() -> (NamedTempFile, IrDb) {
        let tmp = NamedTempFile::new().unwrap();
        let path = tmp.path().to_path_buf();
        let mut db = IrDb::open(&path).unwrap();

        let sf_a = db
            .register_source_file(
                &crate::files::LogicalPath::new("a.xml").unwrap(),
                "a.xml",
                crate::ir::view_files::ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf_a, FIXTURE_A, &crate::odd::conflict::ConflictMap::default())
            .unwrap();
        let sf_b = db
            .register_source_file(
                &crate::files::LogicalPath::new("b.xml").unwrap(),
                "b.xml",
                crate::ir::view_files::ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf_b, FIXTURE_B, &crate::odd::conflict::ConflictMap::default())
            .unwrap();

        let view = db.ensure_view("v").unwrap();
        db.bind_view_file(view, sf_a, crate::ir::view_files::ViewFileKind::Tei, 0)
            .unwrap();
        db.bind_view_file(view, sf_b, crate::ir::view_files::ViewFileKind::Tei, 1)
            .unwrap();
        db.rebuild_route_map(view).unwrap();
        // Cross-view reader joins chunk_orders — populate Layer B
        // with an identity mapping so the resolver finds each chunk.
        db.materialise_layer_b_identity(view).unwrap();

        (tmp, db)
    }

    /// The durable id resolves to the chunk containing its node, inside
    /// the view the caller names.
    #[test]
    fn durable_id_resolves_within_the_named_view() {
        let (_tmp, mut db) = seed_two_file_db();
        // `ensure_view` always inserts, so read back the view the fixture
        // actually built rather than creating a second one.
        let view = db
            .with_lifecycle_tx(|tx| {
                let id: i64 = tx.conn().query_row("SELECT MIN(view_id) FROM route_map", [], |r| r.get(0))?;
                Ok(ViewId(id))
            })
            .unwrap();
        let token_a = crate::ir::durable_id::file_token("a.xml");
        let token_b = crate::ir::durable_id::file_token("b.xml");
        let alpha = crate::ir::durable_id::build(&token_a, crate::ir::durable_id::IdBody::XmlId("alpha"));
        let gamma = crate::ir::durable_id::build(&token_b, crate::ir::durable_id::IdBody::XmlId("gamma"));

        let got = db
            .with_lifecycle_tx(|tx| {
                let a = find_chunk_for_durable_id(tx.conn(), view, &alpha)?;
                let g = find_chunk_for_durable_id(tx.conn(), view, &gamma)?;
                Ok((a, g))
            })
            .unwrap();
        assert_eq!(got.0, Some(0), "alpha lives in file A's chunk");
        assert_eq!(got.1, Some(1), "gamma lives in file B's chunk");
    }

    #[test]
    fn an_unknown_durable_id_does_not_resolve() {
        let (_tmp, mut db) = seed_two_file_db();
        let view = db
            .with_lifecycle_tx(|tx| {
                let id: i64 = tx.conn().query_row("SELECT MIN(view_id) FROM route_map", [], |r| r.get(0))?;
                Ok(ViewId(id))
            })
            .unwrap();
        let got = db
            .with_lifecycle_tx(|tx| find_chunk_for_durable_id(tx.conn(), view, "deadbeef~nope"))
            .unwrap();
        assert_eq!(got, None);
    }

    /// The corpus reuses an `@xml:id` across files 801 times
    /// (`KELLER.G` in 4,206), so the file token is what keeps them
    /// apart. Each id must reach its own file's chunk.
    #[test]
    fn a_shared_xml_id_resolves_per_file() {
        let shared = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">
<text><body><person xml:id="KELLER.G">x</person></body></text></TEI>"#;
        let tmp = NamedTempFile::new().unwrap();
        let mut db = IrDb::open(tmp.path()).unwrap();
        let view = db.ensure_view("v").unwrap();
        for (i, name) in ["one.xml", "two.xml"].iter().enumerate() {
            let sf = db
                .register_source_file(
                    &crate::files::LogicalPath::new(name).unwrap(),
                    name,
                    crate::ir::view_files::ViewFileKind::Tei,
                )
                .unwrap();
            db.load_source_file(sf, shared, &crate::odd::conflict::ConflictMap::default())
                .unwrap();
            db.bind_view_file(view, sf, crate::ir::view_files::ViewFileKind::Tei, i as i32)
                .unwrap();
        }
        db.rebuild_route_map(view).unwrap();
        db.materialise_layer_b_identity(view).unwrap();

        let ids: Vec<String> = ["one.xml", "two.xml"]
            .iter()
            .map(|n| {
                crate::ir::durable_id::build(
                    &crate::ir::durable_id::file_token(n),
                    crate::ir::durable_id::IdBody::XmlId("KELLER.G"),
                )
            })
            .collect();
        assert_ne!(ids[0], ids[1], "the file token keeps them apart");

        let got = db
            .with_lifecycle_tx(|tx| {
                Ok((
                    find_chunk_for_durable_id(tx.conn(), view, &ids[0])?,
                    find_chunk_for_durable_id(tx.conn(), view, &ids[1])?,
                ))
            })
            .unwrap();
        assert_eq!(got.0, Some(0));
        assert_eq!(got.1, Some(1), "the second file's id reaches its own chunk");
    }
    /// D17: the view is an input, never inferred. An id whose node is not
    /// in the named view's chunks does not resolve — it must not silently
    /// fall back to whichever view does contain it.
    #[test]
    fn a_view_that_does_not_contain_the_node_does_not_resolve() {
        let (_tmp, mut db) = seed_two_file_db();
        let seeded = db
            .with_lifecycle_tx(|tx| {
                let id: i64 = tx.conn().query_row("SELECT MIN(view_id) FROM route_map", [], |r| r.get(0))?;
                Ok(ViewId(id))
            })
            .unwrap();
        // A second view with no bound files, so no chunks of its own.
        let empty_view = db.ensure_view("other").unwrap();
        assert_ne!(seeded, empty_view);

        let alpha = crate::ir::durable_id::build(
            &crate::ir::durable_id::file_token("a.xml"),
            crate::ir::durable_id::IdBody::XmlId("alpha"),
        );
        let got = db
            .with_lifecycle_tx(|tx| {
                Ok((
                    find_chunk_for_durable_id(tx.conn(), seeded, &alpha)?,
                    find_chunk_for_durable_id(tx.conn(), empty_view, &alpha)?,
                ))
            })
            .unwrap();
        assert_eq!(got.0, Some(0), "resolves in the view that has the chunk");
        assert_eq!(
            got.1, None,
            "must not fall back to another view — a citation would then \
             depend on view creation order"
        );
    }
}
