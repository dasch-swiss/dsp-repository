//! A reference row's condition: the first row whose selector matches an
//! element and whose condition holds for one of its destinations decides
//! it, with those destinations alone; over the fixture in
//! `crate::support::cross_links`.

use std::collections::HashMap;

use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{driving_file, IrDb};
use datei_web::viewer::entity_links::EntityLinks;
use datei_web::viewer::{render_html_for_chunk_with_links, HighlightSpec, RequestParams};

use crate::support;
use crate::support::cross_links::{self, CrossLinks, PUBLISHED};

/// The fixture with `v1`, `v2` and `v3` painting their `<text>` in a
/// `main` slot and `v1` linking with `rows`.
fn fixture(rows: &str) -> (IrDb, CrossLinks) {
    let mut db = IrDb::open_in_memory().expect("db");
    let views = cross_links::build(&mut db);
    db.with_lifecycle_tx(|tx| {
        for view in [views.v1, views.v2, views.v3] {
            support::seed_default_with_main_text_slot(tx.conn(), view)?;
        }
        view_config::set::<String>(tx, views.v1, &ViewConfigKey::LinksReferences, &rows.into())
    })
    .expect("page setup");
    (db, views)
}

/// `v1`'s first unit in the presenter, requested with `query`.
fn render(rows: &str, query: &[(&str, &str)]) -> (String, IrDb) {
    let (mut db, views) = fixture(rows);
    let params = RequestParams::from_query_map(
        &query
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<HashMap<_, _>>(),
    );
    let links = EntityLinks::presenter("/0002", PUBLISHED.iter().map(|s| s.to_string()).collect());
    let html = db
        .with_lifecycle_tx(|tx| {
            render_html_for_chunk_with_links(
                &datei_web::ReadHandle::new(tx.conn()),
                views.v1,
                0,
                &[],
                &HighlightSpec::default(),
                &params,
                None,
                &links,
            )
        })
        .expect("render");
    (html, db)
}

/// What the `element` with `xml_id` holds between its start tag and its
/// first end tag of that name.
fn inner<'a>(html: &'a str, element: &str, xml_id: &str) -> &'a str {
    let at = html
        .find(&format!(r##"data-xml-id="{xml_id}""##))
        .unwrap_or_else(|| panic!("{xml_id} not rendered: {html}"));
    let open_end = html[at..].find('>').expect("start tag end") + at + 1;
    let close = html[open_end..].find(&format!("</tei-{element}>")).expect("end tag") + open_end;
    &html[open_end..close]
}

/// The fragment of the element with `xml_id` in `a.xml`.
fn fragment(db: &mut IrDb, xml_id: &str) -> String {
    let id = db
        .with_lifecycle_tx(|tx| Ok(cross_links::durable_id(tx.conn(), "a.xml", xml_id)))
        .expect("durable id");
    format!("#{}", urlencoding::encode(&id))
}

/// The address of the element with `xml_id` in `a.xml`'s unit of `v1`.
fn landing(db: &mut IrDb, xml_id: &str) -> String {
    let id = fragment(db, xml_id);
    format!("/0002/v1?at={}{id}", &id[1..])
}

fn content_link(href: &str, text: &str) -> String {
    format!(r##"<a class="datei-link-content" href="{href}">{text}</a>"##)
}

fn sign_link(href: &str) -> String {
    format!(r#"<a class="datei-link-sign" href="{href}" aria-label="Go">→</a>"#)
}

const ON: &str = r#"param(\"datei-x\") == \"on\""#;

/// A `tei-ref` pointer row linking its content under `condition`.
fn content_row(condition: &str) -> String {
    format!(
        r##"{{"selector":"tei-ref","entry":{{"type":"pointer"}},"link":{{"type":"content"}},"condition":"{condition}"}}"##
    )
}

/// A `tei-{element}` row with `entry` linking a sign.
fn sign_row(element: &str, entry: &str) -> String {
    format!(
        r##"{{"selector":"tei-{element}","entry":{entry},"link":{{"type":"sign","at":"start","text":"→","label":"Go"}}}}"##
    )
}

const POINTER: &str = r#"{"type":"pointer"}"#;
const M_NOTE: &str = r#"{"type":"id_rule","pattern":"^(m\\d+)$","replacement":"${1}_note"}"#;

#[test]
fn a_row_applies_only_in_the_state_its_condition_holds_in() {
    let rows = format!("[{}]", content_row(ON));
    let (off, _) = render(&rows, &[]);
    assert_eq!(inner(&off, "ref", "here"), "here", "{off}");
    let (on, mut db) = render(&rows, &[("datei-x", "on")]);
    let href = fragment(&mut db, "a1p");
    assert_eq!(inner(&on, "ref", "here"), content_link(&href, "here"), "{on}");
}

#[test]
fn a_row_whose_condition_fails_lets_the_next_row_decide() {
    let mut sign = sign_row("ref", POINTER);
    sign.insert_str(sign.len() - 1, &format!(r#","condition":"{ON}""#));
    let rows = format!("[{sign},{}]", content_row("true"));
    let (html, mut db) = render(&rows, &[]);
    let href = fragment(&mut db, "a1p");
    assert_eq!(inner(&html, "ref", "here"), content_link(&href, "here"), "{html}");
}

#[test]
fn a_destination_the_condition_fails_for_is_dropped() {
    // `within` points at `a1p` on the page and `a2p` in the next unit: a
    // popover without the condition, one link with it.
    let rows = format!("[{}]", content_row(r#"entryAttr(\"xml:id\") == \"a1p\""#));
    let (html, mut db) = render(&rows, &[]);
    let href = fragment(&mut db, "a1p");
    assert_eq!(inner(&html, "ref", "within"), content_link(&href, "within"), "{html}");
}

#[test]
fn a_destination_one_row_fails_for_is_not_taken_by_the_next() {
    let rows = format!(
        "[{},{}]",
        content_row(r#"entryAttr(\"xml:id\") == \"a1p\""#),
        sign_row("ref", POINTER)
    );
    let (html, mut db) = render(&rows, &[]);
    let here = fragment(&mut db, "a1p");
    let a2p = landing(&mut db, "a2p");
    // `within`'s `a2p` fails the first row, which holds for its `a1p`.
    assert_eq!(inner(&html, "ref", "within"), content_link(&here, "within"), "{html}");
    // `next` points at `a2p` alone: the first row holds for none.
    assert_eq!(inner(&html, "ref", "next"), format!("{}next", sign_link(&a2p)), "{html}");
}

#[test]
fn a_row_without_destinations_is_tested_once_without_an_entry() {
    // The `pointer` row finds nothing for the `anchor` `m1`; the `id_rule`
    // row finds `m1_note` in the next unit.
    let rows = |condition: &str| {
        let mut first = sign_row("anchor", POINTER);
        first.insert_str(first.len() - 1, &format!(r#","condition":"{condition}""#));
        format!("[{first},{}]", sign_row("anchor", M_NOTE))
    };
    let (off, mut db) = render(&rows(ON), &[]);
    let note = landing(&mut db, "m1_note");
    assert_eq!(inner(&off, "anchor", "m1"), sign_link(&note), "{off}");
    let (on, _) = render(&rows(ON), &[("datei-x", "on")]);
    assert_eq!(inner(&on, "anchor", "m1"), "", "{on}");
    let (empty, _) = render(&rows(r#"entryAttr(\"xml:id\") == \"\""#), &[]);
    assert_eq!(inner(&empty, "anchor", "m1"), "", "{empty}");
}

#[test]
fn a_condition_tests_the_relatives_of_the_node_and_the_entry() {
    // `within`'s `a2p` lies in the `div` `a2`; every `ref` lies in `a1`.
    let rows = format!(
        "[{}]",
        content_row(
            r#"hasAncestor(\"node\", \"div\", \"xml:id\", \"a1\") && hasAncestor(\"entry\", \"div\", \"xml:id\", \"a2\")"#
        )
    );
    let (html, mut db) = render(&rows, &[]);
    let a2p = landing(&mut db, "a2p");
    assert_eq!(inner(&html, "ref", "within"), content_link(&a2p, "within"), "{html}");
}

#[test]
fn a_driven_referrer_has_no_chunk_index() {
    // `app_b1` points at `b1`, painted by `v2`; only `v5`, file-driven,
    // and `v2` are published.
    let row = |text: &str, condition: &str| {
        format!(
            r##"{{"selector":"tei-ptr","entry":{{"type":"pointer"}},"link":{{"type":"content"}},"back_link":{{"at":"end","text":"{text}","label":"Back"}},"condition":"{condition}"}}"##
        )
    };
    let rows = format!("[{},{}]", row("C", "chunk.index >= 0"), row("N", "true"));
    let (mut db, views) = fixture("[]");
    let driving = cross_links::DRIVING.replace("a.xml#a1p", "a.xml#app_b1");
    db.with_lifecycle_tx(|tx| {
        driving_file::load(tx.conn(), views.v5, "d.xml", &driving)?;
        view_config::set::<String>(tx, views.v2, &ViewConfigKey::LinksReferences, &rows.as_str().into())
    })
    .expect("setup");
    let links = EntityLinks::presenter("/0002", ["v2", "v5"].map(String::from).into());
    let html = db
        .with_lifecycle_tx(|tx| {
            render_html_for_chunk_with_links(
                &datei_web::ReadHandle::new(tx.conn()),
                views.v2,
                0,
                &[],
                &HighlightSpec::default(),
                &RequestParams::default(),
                None,
                &links,
            )
        })
        .expect("render");
    let id = fragment(&mut db, "app_b1");
    assert_eq!(
        inner(&html, "p", "b1"),
        format!(
            r#"B one<a class="datei-link-back" role="doc-backlink" href="/0002/v5?w=w1{id}" aria-label="Back">N</a>"#
        ),
        "{html}"
    );
}
