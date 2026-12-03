//! Tests of the renderer's reads over a read model the Rebuild's writes build.

use datei_store::viewer::render::*;

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use rusqlite::params;
    use tempfile::NamedTempFile;

    use super::*;
    use crate::config::{InjectAt, LabelGenerator, LabelPart};
    use crate::ir::query::*;
    use crate::ir::types::{NodeId, NodeKind, RenderEvent};
    use crate::ir::view_spec::ValueVariant;
    use crate::ir::writes::*;
    use crate::ir::IrDb;
    use crate::processing::label_generator::RegexCache;
    use crate::viewer::render_chunk::reopened_chain;

    const FIXTURE: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p>x</p></body><back><div xml:space="preserve">
<note xml:id="a">one <hi>i</hi> two</note> <note xml:id="b">two</note> tail <note xml:id="c">three <hi>h</hi></note>
<note xml:id="d"> <hi>deep</hi> </note> <note xml:id="e"/> <note xml:id="f">last</note>
</div></back></text></TEI>"#;

    /// Nested notes, a `Note` spelled in upper case, gaps before end tags and
    /// a second `div` outside the kept sets.
    const NESTED: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body><p>x</p></body><back><div xml:space="preserve">
<note xml:id="a">one <hi>i</hi> <note xml:id="a1">in <hi>j</hi> </note> </note> <Note xml:id="u">up <hi>k</hi> </Note> <note xml:id="b"><hi>b</hi> <note xml:id="b1"><hi>c</hi></note> </note>
<note xml:id="e"/> tail <note xml:id="f"> last <hi>m</hi> </note>
</div><div><note xml:id="g">second <hi>n</hi></note></div></back></text></TEI>"#;

    struct Seed {
        _tmp: NamedTempFile,
        db: IrDb,
    }

    fn seed() -> Seed {
        seed_with(FIXTURE)
    }

    fn seed_with(xml: &str) -> Seed {
        let tmp = NamedTempFile::new().unwrap();
        let mut db = IrDb::open(tmp.path()).unwrap();
        let sf = db
            .register_source_file(
                &crate::files::LogicalPath::new("f.xml").unwrap(),
                "f.xml",
                crate::ir::view_files::ViewFileKind::Tei,
            )
            .unwrap();
        db.load_source_file(sf, xml, &crate::odd::conflict::ConflictMap::default())
            .unwrap();
        Seed { _tmp: tmp, db }
    }

    impl Seed {
        fn id(&self, element: &str, xml_id: Option<&str>) -> NodeId {
            let id: i64 = self
                .db
                .conn()
                .query_row(
                    "SELECT id FROM nodes WHERE lower(element_name) = lower(?1) \
                     AND (?2 IS NULL OR xml_id = ?2) ORDER BY doc_order LIMIT 1",
                    params![element, xml_id],
                    |r| r.get(0),
                )
                .unwrap();
            NodeId(id)
        }

        /// The notes `xml_ids` with the picker `back` and its `div`.
        fn ids(&self, xml_ids: &[&str]) -> HashSet<NodeId> {
            let mut set: HashSet<NodeId> = xml_ids.iter().map(|x| self.id("note", Some(x))).collect();
            set.insert(self.id("back", None));
            set.insert(self.id("div", None));
            set
        }

        /// The range of the picker `back`, rendered with the chain above it,
        /// through `range_end` (the picker's end when `None`).
        fn render(
            &self,
            keep: Option<&HashSet<NodeId>>,
            variants: &[ValueVariant],
            range_end: Option<i64>,
        ) -> UnitEvents {
            let back = self.id("back", None);
            let chain = reopened_chain(self.db.conn(), back, None).unwrap();
            let end = range_end.unwrap_or(fetch_node(self.db.conn(), back).unwrap().subtree_end);
            render_unit_range(self.db.conn(), &chain, back, end, variants, &mut RegexCache::new(), keep).unwrap()
        }
    }

    /// The oracle: the full render of `[start .. end]` with the chain above
    /// `start`, pruned by element depth: an `Open` outside the kept set
    /// drops its whole subtree.
    fn filtered_full(
        seed: &Seed,
        start: NodeId,
        end: i64,
        keep: &HashSet<NodeId>,
        variants: &[ValueVariant],
    ) -> UnitEvents {
        let conn = seed.db.conn();
        let chain = reopened_chain(conn, start, None).unwrap();
        let mut keep = keep.clone();
        keep.extend(chain.iter().map(|c| c.id));
        let full = render_unit_range(conn, &chain, start, end, variants, &mut RegexCache::new(), None).unwrap();
        let mut events = Vec::new();
        let mut skip_depth = 0usize;
        for ev in full.events {
            match &ev {
                RenderEvent::Open { node_id, .. } => {
                    if skip_depth > 0 || !keep.contains(node_id) {
                        skip_depth += 1;
                        continue;
                    }
                }
                RenderEvent::Close { .. } => {
                    if skip_depth > 0 {
                        skip_depth -= 1;
                        continue;
                    }
                }
                _ => {
                    if skip_depth > 0 {
                        continue;
                    }
                }
            }
            events.push(ev);
        }
        UnitEvents { events, body_start: full.body_start, present: full.present }
    }

    /// [`filtered_full`] over the picker `back` through `range_end` (the
    /// picker's end when `None`).
    fn filtered_back(
        seed: &Seed,
        keep: &HashSet<NodeId>,
        variants: &[ValueVariant],
        range_end: Option<i64>,
    ) -> Vec<RenderEvent> {
        let back = seed.id("back", None);
        let end = range_end.unwrap_or(fetch_node(seed.db.conn(), back).unwrap().subtree_end);
        filtered_full(seed, back, end, keep, variants).events
    }

    fn assert_same(seed: &Seed, keep: &[&str], variants: &[ValueVariant]) -> Vec<RenderEvent> {
        let keep = seed.ids(keep);
        let expected = filtered_back(seed, &keep, variants, None);
        let got = seed.render(Some(&keep), variants, None).events;
        assert_eq!(got, expected);
        got
    }

    fn label_inserts(events: &[RenderEvent]) -> Vec<&str> {
        events
            .iter()
            .filter_map(|e| match e {
                RenderEvent::LabelInsert { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn note_counter() -> Vec<ValueVariant> {
        vec![ValueVariant {
            selector: crate::processing::selector_match::parse("tei-note").unwrap(),
            label_generator: LabelGenerator {
                parts: vec![LabelPart::Text { value: "N".to_string() }, LabelPart::Counter],
                inject_at: InjectAt::Start,
            },
            order_idx: 0,
        }]
    }

    fn open_ids(events: &[RenderEvent]) -> Vec<Option<String>> {
        events
            .iter()
            .filter_map(|e| match e {
                RenderEvent::Open { xml_id, name, .. } if name == "note" => Some(xml_id.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn kept_entries_between_skipped_ones_keep_the_mixed_content_and_gaps() {
        let seed = seed();
        let events = assert_same(&seed, &["a", "c", "f"], &[]);
        assert_eq!(open_ids(&events), ["a", "c", "f"].map(|x| Some(x.to_string())));
        assert!(events.contains(&RenderEvent::Space));
        assert!(events
            .iter()
            .any(|e| matches!(e, RenderEvent::Text { text, .. } if text.contains("tail"))));
        assert_same(&seed, &["b"], &[]);
        assert_same(&seed, &["d", "e"], &[]);
    }

    #[test]
    fn a_counter_counts_the_skipped_elements_of_the_same_name() {
        let seed = seed();
        let events = assert_same(&seed, &["c", "f"], &note_counter());
        assert_eq!(label_inserts(&events), ["N3", "N6"]);
    }

    #[test]
    fn a_kept_entry_whose_ancestors_are_not_kept_renders_nothing() {
        let seed = seed();
        // The range starts at `TEI` with no chain, and `TEI` is not kept.
        let tei = seed.id("TEI", None);
        let end = fetch_node(seed.db.conn(), tei).unwrap().subtree_end;
        let keep = seed.ids(&["c"]);
        let unit = render_unit_range(seed.db.conn(), &[], tei, end, &[], &mut RegexCache::new(), Some(&keep)).unwrap();
        assert!(unit.present);
        assert!(unit.events.is_empty());
    }

    #[test]
    fn a_kept_entry_with_no_leaf_in_the_range_is_dropped() {
        let seed = seed();
        // The range ends inside `b`: `c` and `f` hold no leaf in it.
        let end = seed
            .db
            .conn()
            .query_row(
                "SELECT doc_order FROM nodes WHERE text_value = 'two' ORDER BY doc_order LIMIT 1",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap();
        let keep = seed.ids(&["b", "c"]);
        let got = seed.render(Some(&keep), &[], Some(end)).events;
        assert_eq!(got, filtered_back(&seed, &keep, &[], Some(end)));
        assert_eq!(open_ids(&got), [Some("b".to_string())]);
    }

    #[test]
    fn a_kept_ancestor_whose_only_leaf_is_in_a_skipped_descendant_is_present() {
        let seed = seed();
        // Keep `d` but not its `hi`, which holds the only leaf of `d`.
        let events = assert_same(&seed, &["d"], &[]);
        assert_eq!(open_ids(&events), [Some("d".to_string())]);
        assert!(!events.iter().any(|e| matches!(
            e,
            RenderEvent::Open { name, .. } if name == "hi"
        )));
    }

    #[test]
    fn a_range_without_a_leaf_is_not_present() {
        let seed = seed();
        let back = seed.id("back", None);
        let end = fetch_node(seed.db.conn(), back).unwrap().doc_order;
        let unit = seed.render(Some(&seed.ids(&[])), &[], Some(end));
        assert!(!unit.present);
        assert!(unit.events.is_empty());
    }

    #[test]
    fn a_range_starting_at_a_text_node_renders_what_the_filter_keeps() {
        let seed = seed();
        let conn = seed.db.conn();
        let text = NodeId(
            conn.query_row(
                "SELECT id FROM nodes WHERE text_value = 'tail' OR text_value LIKE '%tail%' \
                 ORDER BY doc_order LIMIT 1",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap(),
        );
        let end = fetch_node(conn, seed.id("back", None)).unwrap().subtree_end;
        let keep = seed.ids(&["c", "f"]);
        let expected = filtered_full(&seed, text, end, &keep, &[]);
        let chain = reopened_chain(conn, text, None).unwrap();
        let got = render_unit_range(conn, &chain, text, end, &[], &mut RegexCache::new(), Some(&keep)).unwrap();
        assert_eq!(got.events, expected.events);
        assert_eq!(got.present, expected.present);
        assert!(got.present);
    }

    fn hi_counter() -> ValueVariant {
        ValueVariant {
            selector: crate::processing::selector_match::parse("tei-hi").unwrap(),
            label_generator: LabelGenerator { parts: vec![LabelPart::Counter], inject_at: InjectAt::End },
            order_idx: 1,
        }
    }

    /// Every range `[start .. end]` inside `back` that starts at an element,
    /// under each kept set and with and without counters: the narrowed read
    /// renders what the filtered full render keeps.
    fn assert_every_range_same(xml: &str, keep_sets: &[(&[&str], bool)]) {
        let seed = seed_with(xml);
        let conn = seed.db.conn();
        let back = fetch_node(conn, seed.id("back", None)).unwrap();
        let starts: Vec<NodeId> = conn
            .prepare(
                "SELECT id FROM nodes WHERE doc_order BETWEEN ?1 AND ?2 \
                 AND element_name IS NOT NULL ORDER BY doc_order",
            )
            .unwrap()
            .query_map(params![back.doc_order, back.subtree_end], |r| Ok(NodeId(r.get(0)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut counter_variants = note_counter();
        counter_variants.push(hi_counter());
        for (xml_ids, with_descendants) in keep_sets {
            let mut keep: HashSet<NodeId> = xml_ids
                .iter()
                .map(|x| {
                    conn.query_row("SELECT id FROM nodes WHERE xml_id = ?1", params![x], |r| Ok(NodeId(r.get(0)?)))
                        .unwrap()
                })
                .collect();
            if *with_descendants {
                for id in keep.clone() {
                    let n = fetch_node(conn, id).unwrap();
                    keep.extend(
                        fetch_range_nodes(conn, id, n.subtree_end)
                            .unwrap()
                            .iter()
                            .filter(|d| d.kind == NodeKind::Element)
                            .map(|d| d.id),
                    );
                }
            }
            for &start in &starts {
                let start_order = fetch_node(conn, start).unwrap().doc_order;
                let chain = reopened_chain(conn, start, None).unwrap();
                for end in start_order..=back.subtree_end {
                    for variants in [&[][..], &counter_variants[..]] {
                        let expected = filtered_full(&seed, start, end, &keep, variants);
                        let got =
                            render_unit_range(conn, &chain, start, end, variants, &mut RegexCache::new(), Some(&keep))
                                .unwrap();
                        let at = format!("keep {xml_ids:?}, start {start:?}, end {end}");
                        assert_eq!(got.events, expected.events, "{at}");
                        assert_eq!(got.present, expected.present, "{at}");
                        if got.present {
                            assert_eq!(got.body_start, expected.body_start, "{at}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_range_of_the_notes_renders_what_the_filter_keeps() {
        assert_every_range_same(
            FIXTURE,
            &[
                (&[], false),
                (&["a", "c", "f"], false),
                (&["b", "d"], true),
                (&["a", "b", "c", "d", "e", "f"], true),
            ],
        );
    }

    #[test]
    fn every_range_of_nested_notes_renders_what_the_filter_keeps() {
        // `a1` and `b1` alone sit inside skipped notes; `u` is the upper-case
        // `Note`, counted with the `note`s.
        assert_every_range_same(
            NESTED,
            &[
                (&["a1"], true),
                (&["b1", "f"], true),
                (&["a", "a1", "e"], false),
                (&["u", "f", "g"], true),
                (&["b", "b1"], true),
            ],
        );
    }

    #[test]
    fn a_counter_counts_skipped_upper_case_spellings_and_nested_entries() {
        let seed = seed_with(NESTED);
        let keep: HashSet<NodeId> = [seed.id("back", None), seed.id("div", None), seed.id("note", Some("f"))].into();
        let events = seed.render(Some(&keep), &note_counter(), None).events;
        // a, a1, u (Note), b, b1, e precede f.
        assert_eq!(label_inserts(&events), ["N7"]);
    }
}
