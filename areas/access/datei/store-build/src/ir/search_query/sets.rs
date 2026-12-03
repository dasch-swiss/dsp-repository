//! The writes of `ir/search_query/sets`; its reads are `datei_store`'s.

pub use datei_store::ir::search_query::sets::*;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Instant;

    use super::*;
    use crate::ir::search_query::error::{Clock, Stop};
    use crate::ir::search_query::{search, Case, Form, SearchOutcome, Switches, Vocabulary};
    use crate::ir::search_result_sets::ResultSet;
    use crate::ir::view_files::ViewFileKind;
    use crate::ir::writes::*;
    use crate::ir::{search_index, IrDb};
    use crate::odd::conflict::ConflictMap;

    #[test]
    fn reading_occurrences_stops_at_a_passed_deadline() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let mut db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
        let view = db.ensure_view("Edition").expect("view");
        let sf = db
            .register_source_file(&crate::files::LogicalPath::new("a.xml").unwrap(), "a.xml", ViewFileKind::Tei)
            .expect("register");
        let tei = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>
            <p>rot <persName>Hans</persName></p></body></text></TEI>"#;
        db.load_source_file(sf, tei, &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, 0).expect("bind");
        db.rebuild_route_map(view).expect("route map");
        db.materialise_layer_b_identity(view).expect("layer b");
        search_index::build(&mut db, |_| {}).expect("build");
        let set: ResultSet =
            serde_json::from_str(r#"{"id":"persons","name":"Persons","element":"persName"}"#).expect("set");
        let switches = Switches {
            form: Form::Normalized,
            case: Case::Insensitive,
            fuzzy: false,
        };
        db.with_lifecycle_tx(|tx| {
            let conn = tx.conn();
            let profile = IrDb::get_search_profile_in_conn(conn).expect("profile");
            let vocab = Vocabulary::load(conn).expect("load").expect("built");
            let later = Instant::now() + std::time::Duration::from_secs(60);
            let words = match search(conn, &vocab, &profile, "hans", switches, None, None, later).expect("search") {
                SearchOutcome::Matched { words, .. } => words,
                other => panic!("{other:?}"),
            };
            let rows = view_rows(&words, view, &mut Clock::new(None)).expect("rows");
            let placed = place(conn, &set, &rows, &mut Clock::new(None)).expect("place");
            assert_eq!(placed.split, [true], "the row is on the token path");
            let split = BTreeSet::from([rows[0].row.row_id]);
            let positions =
                occurrence_positions(conn, switches.form, &words, &split, &mut Clock::new(Some(Instant::now())));
            assert!(matches!(positions, Err(Stop::Deadline)));
            Ok(())
        })
        .expect("tx");
    }

    #[test]
    fn region_splits_equals_ranges_splits() {
        use crate::ir::search_query::dimensions::Region;
        let mut seed = 11_u64;
        let mut below = |n: i64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) % n as u64) as i64
        };
        for _ in 0..500 {
            // Disjoint, non-touching intervals, as ranges and as a region.
            let intervals: Vec<(i64, i64)> = (0..below(8))
                .map(|_| {
                    let start = below(40);
                    (start, start + below(8))
                })
                .collect();
            let region = Region::new(intervals);
            let mut ranges = Ranges::default();
            for (i, &(start, end)) in region.intervals().iter().enumerate() {
                ranges.push(i as i64, start, end);
            }
            for first in 0..50 {
                for last in first..first + 6 {
                    assert_eq!(
                        region.splits(first, last),
                        ranges.splits(first, last),
                        "{:?} splits [{first}, {last}]",
                        region.intervals()
                    );
                }
            }
        }
    }
}
