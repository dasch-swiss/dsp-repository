//! The destinations of a reference: where each pointer token of a matched
//! element leads, and the referrers of an entry, over the fixture in
//! `crate::support::cross_links`.

use std::collections::{HashMap, HashSet};

use datei_store_build::config::ReferenceRow;
use datei_store_build::ir::chunk_labels::stored_labels_by_position;
use datei_store_build::ir::query::{ref_targets_bulk, RefTarget};
use datei_store_build::ir::view_files::views_bound_to_files;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, NodeId, ViewId};
use datei_store_build::processing::dom_generator_ir::LinkKind;
use datei_store_build::processing::link_text::LinkHost;
use datei_store_build::processing::references::compile;
use datei_web::viewer::back_links::{referrer_candidates, referrers, Refers};
use datei_web::viewer::destinations::{destinations_of, Destination, PagePlace, ViewReads};
use datei_web::viewer::entity_links::{EntityLinks, LinkSurface};
use rusqlite::Connection;

use crate::support::cross_links::{self, durable_id, node, CrossLinks, PUBLISHED};

/// The reading state of the painted page.
const CARRIED: &str = "&hide=apparatus";

fn fixture() -> (IrDb, CrossLinks) {
    let mut db = IrDb::open_in_memory().expect("db");
    let fixture = cross_links::build(&mut db);
    (db, fixture)
}

fn read<R>(db: &mut IrDb, f: impl FnOnce(&Connection) -> R) -> R {
    db.with_lifecycle_tx(|tx| Ok(f(tx.conn()))).expect("read")
}

#[test]
fn every_token_of_a_source_is_read_in_order() {
    let (mut db, _) = fixture();
    read(&mut db, |conn| {
        let mixed = node(conn, "a.xml", "mixed");
        let twice = node(conn, "a.xml", "twice");
        let targets = ref_targets_bulk(conn, &[mixed, twice]).expect("targets");
        assert_eq!(
            targets[&mixed],
            vec![
                RefTarget::Unresolved,
                RefTarget::Node(node(conn, "b.xml", "b2")),
                RefTarget::External("http://example.org/y".into()),
            ]
        );
        assert_eq!(targets[&twice], vec![RefTarget::External("https://example.org/x".into()); 2]);
    });
}

#[test]
fn the_views_bound_to_files_give_id_slug_and_label() {
    let (mut db, f) = fixture();
    let views = read(&mut db, |conn| views_bound_to_files(conn, &[f.b, f.c]).expect("views"));
    let got: Vec<(ViewId, &str, &str)> = views.iter().map(|v| (v.view_id, v.slug.as_str(), v.label.as_str())).collect();
    assert_eq!(
        got,
        vec![
            (f.v1, "v1", "Erste"),
            (f.v2, "v2", "Zweite"),
            (f.v3, "v3", "Dritte"),
            (f.v4, "v4", "Vierte"),
        ]
    );
}

#[test]
fn a_unit_has_its_stored_label_by_position() {
    let (mut db, f) = fixture();
    let (v1, v3) = read(&mut db, |conn| {
        (
            stored_labels_by_position(conn, f.v1).expect("v1"),
            stored_labels_by_position(conn, f.v3).expect("v3"),
        )
    });
    assert_eq!(
        v1,
        vec![
            Some("A eins".to_string()),
            Some("A zwei".to_string()),
            Some("B eins".to_string()),
            None,
        ]
    );
    // A view without chunks has one unit and no stored label for it.
    assert!(v3.is_empty(), "{v3:?}");
}

#[test]
fn a_token_into_a_missing_file_is_unresolved() {
    let (mut db, _) = fixture();
    read(&mut db, |conn| {
        let missing = node(conn, "a.xml", "missing");
        let targets = ref_targets_bulk(conn, &[missing]).expect("targets");
        assert_eq!(targets[&missing], vec![RefTarget::Unresolved]);
    });
}

fn presenter(view: ViewId) -> LinkSurface {
    let published = PUBLISHED.iter().map(|s| s.to_string()).collect();
    LinkSurface::new(&EntityLinks::presenter("/0002", published), view, CARRIED).expect("surface")
}

fn preview(view: ViewId) -> LinkSurface {
    LinkSurface::new(&EntityLinks::preview("0002"), view, CARRIED).expect("surface")
}

/// The destinations of the `ref`s of `a.xml` with the ids `refs`, by id, on
/// a page holding the elements of `a.xml` with the ids `held`.
fn destinations(
    conn: &Connection,
    surface: &LinkSurface,
    held: &[&str],
    refs: &[&str],
) -> HashMap<String, Vec<Destination>> {
    let held: HashSet<_> = held.iter().map(|id| node(conn, "a.xml", id)).collect();
    let sources: Vec<_> = refs.iter().map(|id| node(conn, "a.xml", id)).collect();
    let entries = ref_targets_bulk(conn, &sources).expect("targets");
    let found = destinations_of(
        &datei_web::ReadHandle::new(conn),
        Some(surface),
        &PagePlace { view_label: "Erste".into(), unit_label: None, position: 0 },
        &held,
        entries,
        &mut ViewReads::default(),
    )
    .expect("destinations");
    refs.iter()
        .zip(&sources)
        .filter_map(|(id, source)| Some((id.to_string(), found.get(source)?.clone())))
        .collect()
}

/// The address `base` gives the element with `xml_id` in `path`.
fn landing(conn: &Connection, base: &str, path: &str, xml_id: &str, carried: &str) -> String {
    let id = urlencoding::encode(&durable_id(conn, path, xml_id)).into_owned();
    format!("{base}?at={id}{carried}#{id}")
}

fn unit(
    href: String,
    node: NodeId,
    view: ViewId,
    view_label: &str,
    unit_label: Option<&str>,
    position: usize,
    same_view: bool,
) -> Destination {
    Destination::Unit {
        node,
        href,
        view,
        view_label: view_label.into(),
        unit_label: unit_label.map(Into::into),
        position,
        same_view,
    }
}

fn web(url: &str) -> Destination {
    Destination::External { url: url.into(), kind: LinkKind::Web }
}

#[test]
fn a_target_two_published_views_hold_leads_to_a_unit_of_each() {
    let (mut db, f) = fixture();
    read(&mut db, |conn| {
        assert_eq!(
            destinations(conn, &presenter(f.v1), &[], &["to_b"]),
            HashMap::from([(
                "to_b".to_string(),
                vec![
                    unit(
                        landing(conn, "/0002/v1", "b.xml", "b1", CARRIED),
                        node(conn, "b.xml", "b1"),
                        f.v1,
                        "Erste",
                        Some("B eins"),
                        2,
                        true
                    ),
                    unit(
                        landing(conn, "/0002/v2", "b.xml", "b1", ""),
                        node(conn, "b.xml", "b1"),
                        f.v2,
                        "Zweite",
                        Some("B eins"),
                        0,
                        false
                    ),
                ],
            )])
        );
    });
}

#[test]
fn a_target_only_a_view_without_chunks_holds_leads_to_its_one_unit() {
    let (mut db, f) = fixture();
    read(&mut db, |conn| {
        assert_eq!(
            destinations(conn, &presenter(f.v1), &[], &["to_c"]),
            HashMap::from([(
                "to_c".to_string(),
                vec![unit(
                    landing(conn, "/0002/v3", "c.xml", "c1", ""),
                    node(conn, "c.xml", "c1"),
                    f.v3,
                    "Dritte",
                    None,
                    0,
                    false
                )],
            )])
        );
    });
}

#[test]
fn a_target_only_an_unpublished_view_holds_leads_there_from_the_preview() {
    let (mut db, f) = fixture();
    read(&mut db, |conn| {
        let on_presenter = destinations(conn, &presenter(f.v1), &[], &["to_b", "to_b_front"]);
        assert_eq!(on_presenter.keys().collect::<Vec<_>>(), ["to_b"]);
        let base = format!("/0002/view/{}/preview", f.v4.0);
        assert_eq!(
            destinations(conn, &preview(f.v1), &[], &["to_b_front"]),
            HashMap::from([(
                "to_b_front".to_string(),
                vec![unit(
                    landing(conn, &base, "b.xml", "b_front", ""),
                    node(conn, "b.xml", "b_front"),
                    f.v4,
                    "Vierte",
                    None,
                    0,
                    false
                )],
            )])
        );
    });
}

#[test]
fn only_a_view_whose_units_hold_the_target_is_a_destination() {
    let (mut db, f) = fixture();
    read(&mut db, |conn| {
        // `a_front` is in a file `v1` (in no unit) and the file-driven `v5`
        // bind; `a2p` in `v1`'s second unit.
        let found = destinations(conn, &preview(f.v1), &[], &["to_a_front", "next"]);
        let base = format!("/0002/view/{}/preview", f.v1.0);
        assert_eq!(
            found,
            HashMap::from([(
                "next".to_string(),
                vec![unit(
                    landing(conn, &base, "a.xml", "a2p", CARRIED),
                    node(conn, "a.xml", "a2p"),
                    f.v1,
                    "Erste",
                    Some("A zwei"),
                    1,
                    true
                )],
            )])
        );
    });
}

#[test]
fn a_target_in_the_same_file_named_by_filename_leads_to_its_unit() {
    let (mut db, f) = fixture();
    read(&mut db, |conn| {
        assert_eq!(
            destinations(conn, &presenter(f.v1), &[], &["next"]),
            HashMap::from([(
                "next".to_string(),
                vec![unit(
                    landing(conn, "/0002/v1", "a.xml", "a2p", CARRIED),
                    node(conn, "a.xml", "a2p"),
                    f.v1,
                    "Erste",
                    Some("A zwei"),
                    1,
                    true
                )],
            )])
        );
    });
}

#[test]
fn a_target_the_page_holds_leads_to_its_fragment() {
    let (mut db, f) = fixture();
    read(&mut db, |conn| {
        let id = urlencoding::encode(&durable_id(conn, "a.xml", "a1p")).into_owned();
        assert_eq!(
            destinations(conn, &presenter(f.v1), &["a1p"], &["here"]),
            HashMap::from([(
                "here".to_string(),
                vec![Destination::OnPage { node: node(conn, "a.xml", "a1p"), href: format!("#{id}") }],
            )])
        );
    });
}

#[test]
fn unresolved_tokens_drop_out_of_the_destinations() {
    let (mut db, f) = fixture();
    read(&mut db, |conn| {
        // `absent` names an id `b.xml` lacks, `missing` a file the project
        // lacks; `mixed` adds a target in `b.xml` and a URL to such a token.
        assert_eq!(
            destinations(conn, &presenter(f.v1), &[], &["absent", "missing", "mixed"]),
            HashMap::from([(
                "mixed".to_string(),
                vec![
                    unit(
                        landing(conn, "/0002/v1", "b.xml", "b2", CARRIED),
                        node(conn, "b.xml", "b2"),
                        f.v1,
                        "Erste",
                        None,
                        3,
                        true
                    ),
                    unit(
                        landing(conn, "/0002/v2", "b.xml", "b2", ""),
                        node(conn, "b.xml", "b2"),
                        f.v2,
                        "Zweite",
                        Some("B zwei"),
                        1,
                        false
                    ),
                    web("http://example.org/y"),
                ],
            )])
        );
    });
}

#[test]
fn http_https_and_mailto_urls_are_destinations_once_each() {
    let (mut db, f) = fixture();
    read(&mut db, |conn| {
        // `ftp` names an `ftp://` URL; `twice` one URL twice.
        assert_eq!(
            destinations(conn, &presenter(f.v1), &[], &["web", "mail", "ftp", "twice"]),
            HashMap::from([
                ("web".to_string(), vec![web("https://example.org/a?b=1&c=2")]),
                (
                    "mail".to_string(),
                    vec![Destination::External { url: "mailto:info@example.org".into(), kind: LinkKind::Mail }]
                ),
                ("twice".to_string(), vec![web("https://example.org/x")]),
            ])
        );
    });
}

/// The referrers of the entries `(path, xml:id)` under the reference rows
/// `json`, by the entry's `xml:id`, each as its referrers' `xml:id`s and
/// its back-link's text.
fn referrers_of(conn: &Connection, json: &str, entries: &[(&str, &str)]) -> HashMap<String, (Vec<String>, String)> {
    let rows: Vec<ReferenceRow> = serde_json::from_str(json).expect("rows");
    let rows = compile(&rows).expect("compile");
    let wanted: HashSet<NodeId> = entries.iter().map(|(path, xml_id)| node(conn, path, xml_id)).collect();
    let xml_id = |n: NodeId| -> String {
        conn.query_row("SELECT xml_id FROM nodes WHERE id = ?1", [n.0], |r| r.get(0))
            .expect("xml:id")
    };
    let candidates = referrer_candidates(&datei_web::ReadHandle::new(conn), &rows, &wanted).expect("candidates");
    referrers(&datei_web::ReadHandle::new(conn), &rows, &candidates, &HashMap::new())
        .expect("referrers")
        .into_iter()
        .map(|(entry, found)| {
            let back_link = match &found[0].refers {
                Refers::Under(row) => row
                    .back_link
                    .as_ref()
                    .expect("back-link")
                    .text
                    .render(None, LinkHost { attrs: &[], xml_id: None }),
                Refers::Candidates(_) => panic!("rows without a condition decide alone"),
            };
            (xml_id(entry), (found.into_iter().map(|r| xml_id(r.node)).collect(), back_link))
        })
        .collect()
}

#[test]
fn a_pointer_entry_is_referred_to_by_the_elements_a_back_link_row_decides() {
    let (mut db, _) = fixture();
    read(&mut db, |conn| {
        // The `ref`s into `b1` and `b2` and the `ptr` into `b1` are decided
        // by rows that declare no back-link.
        let rows = r##"[
            {"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"}},
            {"selector":"tei-ptr[data-target=\"b.xml#b1\"]","entry":{"type":"pointer"},
             "link":{"type":"content"}},
            {"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"content"},
             "back_link":{"at":"end","text":"↩","label":"Back"}}
        ]"##;
        assert_eq!(
            referrers_of(conn, rows, &[("b.xml", "b1"), ("b.xml", "b2"), ("c.xml", "c1")]),
            HashMap::from([(
                "b2".to_string(),
                (vec!["app_b2".to_string(), "c_app_b2".to_string()], "↩".to_string())
            )])
        );
    });
}

#[test]
fn an_id_rule_entry_is_referred_to_by_the_element_whose_rule_names_it() {
    let (mut db, _) = fixture();
    read(&mut db, |conn| {
        let rows = r##"[{"selector":"tei-anchor","entry":{"type":"id_rule","pattern":"^(m\\d+)$","replacement":"${1}_note"},
            "link":{"type":"content"},"back_link":{"at":"start","text":"^","label":"Back"}}]"##;
        assert_eq!(
            referrers_of(conn, rows, &[("a.xml", "m1_note"), ("a.xml", "a2p")]),
            HashMap::from([("m1_note".to_string(), (vec!["m1".to_string()], "^".to_string()))])
        );
    });
}

const X: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>
<p xml:id="x1">one</p><p xml:id="x2">two</p>
<anchor xml:id="ref.to.x1"/><anchor xml:id="ref.to.x2"/><anchor xml:id="r7xx1"/><anchor xml:id="other"/>
</body></text></TEI>"#;

const Y: &str = r#"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>
<p xml:id="y1">one</p><anchor xml:id="ref.to.y1"/><anchor xml:id="ref.to.x1"/><anchor xml:id="r7xy1"/>
</body></text></TEI>"#;

fn two_files() -> IrDb {
    let mut db = IrDb::open_in_memory().expect("db");
    for (path, tei) in [("x.xml", X), ("y.xml", Y)] {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                datei_store_build::ir::ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, tei, &datei_store_build::odd::conflict::ConflictMap::default())
            .expect("load");
    }
    db
}

fn id_rule_rows(pattern: &str, replacement: &str) -> String {
    format!(
        r##"[{{"selector":"tei-anchor","entry":{{"type":"id_rule","pattern":"{pattern}","replacement":"{replacement}"}},
        "link":{{"type":"content"}},"back_link":{{"at":"start","text":"^","label":"Back"}}}}]"##
    )
}

const ENTRIES: [(&str, &str); 3] = [("x.xml", "x1"), ("x.xml", "x2"), ("y.xml", "y1")];

#[test]
fn an_invertible_id_rule_lists_the_referrers_in_every_entry_file() {
    let mut db = two_files();
    read(&mut db, |conn| {
        let found = referrers_of(conn, &id_rule_rows(r"^ref\\.to\\.(.+)$", "$1"), &ENTRIES);
        let sorted = |k: &str| {
            let mut v = found[k].0.clone();
            v.sort();
            v
        };
        assert_eq!(found.len(), 3);
        assert_eq!(sorted("x1"), ["ref.to.x1"]);
        assert_eq!(sorted("x2"), ["ref.to.x2"]);
        assert_eq!(sorted("y1"), ["ref.to.y1"]);
    });
}

#[test]
fn a_non_invertible_id_rule_lists_the_same_referrers_as_its_invertible_form() {
    let mut db = two_files();
    read(&mut db, |conn| {
        // The unescaped dots make the same rule non-invertible.
        let invertible = referrers_of(conn, &id_rule_rows(r"^ref\\.to\\.(.+)$", "$1"), &ENTRIES);
        let full = referrers_of(conn, &id_rule_rows(r"^ref.to.(.+)$", "$1"), &ENTRIES);
        assert_eq!(full, invertible);
    });
}

#[test]
fn a_non_invertible_id_rule_lists_its_referrers_by_the_full_read() {
    let mut db = two_files();
    read(&mut db, |conn| {
        let found = referrers_of(conn, &id_rule_rows(r"^r(\\d+)x(.+)$", "$2"), &ENTRIES);
        assert_eq!(
            found,
            HashMap::from([
                ("x1".to_string(), (vec!["r7xx1".to_string()], "^".to_string())),
                ("y1".to_string(), (vec!["r7xy1".to_string()], "^".to_string())),
            ])
        );
    });
}
