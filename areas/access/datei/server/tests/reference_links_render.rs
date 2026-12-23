//! A reference with one destination links to it wherever it is: on the
//! page, in another unit of the painted view, in another view, or out of
//! the edition; a reference with several opens a popover listing them; a
//! sign row links its sign instead of the content; an entry links back to
//! the elements referring to it wherever they are; a table's `node` part
//! and a file-driven cell link as the text does; every link on every unit
//! of every published view lands on a page carrying its target; over the
//! fixture in `crate::support::cross_links`.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::config::{Toggle, ToggleOption};
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::edited_css_seed::{seed_reference_link_rows, REFERENCE_LINK_GROUP};
use datei_store_build::ir::page_setup::{self, InsertPosition};
use datei_store_build::ir::types::SlotKind;
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{driving_file, view_edited_styles, IrDb, ViewId};
use datei_web::viewer::entity_links::EntityLinks;
use datei_web::viewer::{render_html_for_chunk_with_links, HighlightSpec, RequestParams};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;
use crate::support::cross_links::{self, CrossLinks, PUBLISHED};
use crate::support::render::RenderExt;

const CONTENT_ROWS: &str = r##"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"}}]"##;
const NUMBER_ROWS: &str =
    r##"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"number","at":"start"}}]"##;

struct Fx {
    dir: TempDir,
    db: IrDb,
    views: CrossLinks,
}

/// The fixture in project `0002` under a temporary assets directory; `v1`,
/// `v2` and `v3` paint their `<text>` in a `main` slot, `v1` beside a
/// hideable `side` slot, and `v1` links its `ref`s with `rows`.
fn fixture(rows: &str) -> Fx {
    let dir = TempDir::new().expect("tempdir");
    let project = dir.path().join("0002");
    std::fs::create_dir_all(&project).expect("mkdir");
    let mut db = IrDb::open(&project.with_extension("sqlite")).expect("open");
    let views = cross_links::build(&mut db);
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        for view in [views.v1, views.v2, views.v3] {
            support::seed_default_with_main_text_slot(conn, view)?;
        }
        let item = page_setup::insert_item_in_row(conn, views.v1, 0, InsertPosition::Right)?;
        let side = page_setup::create_slot(
            conn,
            views.v1,
            "side",
            SlotKind::Text,
            page_setup::SlotFlags::default(),
            "front",
            None,
        )?;
        page_setup::bind_item_to_slot(conn, item, Some(side))?;
        page_setup::set_item_hideable(conn, views.v1, item, true, "side")?;
        view_config::set::<String>(tx, views.v1, &ViewConfigKey::LinksReferences, &rows.into())
    })
    .expect("page setup");
    Fx { dir, db, views }
}

impl Fx {
    /// `v1`'s first unit with the `side` slot hidden.
    fn render(&mut self, links: &EntityLinks) -> String {
        self.render_unit(self.views.v1, 0, links)
    }

    /// The unit at `position` of `view`, requested with the `side` slot
    /// hidden.
    fn render_unit(&mut self, view: ViewId, position: usize, links: &EntityLinks) -> String {
        let params = RequestParams::from_query_map(&HashMap::from([("hide-slot".to_string(), "side".to_string())]));
        self.db
            .with_lifecycle_tx(|tx| {
                render_html_for_chunk_with_links(
                    &datei_web::ReadHandle::new(tx.conn()),
                    view,
                    position,
                    &[],
                    &HighlightSpec::default(),
                    &params,
                    None,
                    links,
                )
            })
            .expect("render")
    }

    fn durable(&mut self, path: &str, xml_id: &str) -> String {
        let id = self
            .db
            .with_lifecycle_tx(|tx| Ok(cross_links::durable_id(tx.conn(), path, xml_id)))
            .expect("durable id");
        urlencoding::encode(&id).into_owned()
    }

    /// The address `base` gives the element with `xml_id` in `path`, as
    /// rendered: `carried` attribute-escaped.
    fn landing(&mut self, base: &str, path: &str, xml_id: &str, carried: &str) -> String {
        let id = self.durable(path, xml_id);
        format!("{base}?at={id}{carried}#{id}")
    }
}

fn presenter() -> EntityLinks {
    EntityLinks::presenter("/0002", PUBLISHED.iter().map(|s| s.to_string()).collect())
}

/// The content link of the `ref` with `xml_id`: `class` and `href` as
/// rendered, around `text`.
fn content_link(class: &str, href: &str, text: &str) -> String {
    format!(r##"<a class="{class}" href="{href}">{text}</a>"##)
}

/// What the `ref` with `xml_id` holds between its start and end tags.
fn inner<'a>(html: &'a str, xml_id: &str) -> &'a str {
    inner_of(html, "ref", xml_id)
}

/// What the `element` with `xml_id` holds between its start tag and its
/// first end tag of that name.
fn inner_of<'a>(html: &'a str, element: &str, xml_id: &str) -> &'a str {
    let at = html
        .find(&format!(r##"data-xml-id="{xml_id}""##))
        .unwrap_or_else(|| panic!("{xml_id} not rendered: {html}"));
    let open_end = html[at..].find('>').expect("start tag end") + at + 1;
    let close = html[open_end..].find(&format!("</tei-{element}>")).expect("end tag") + open_end;
    &html[open_end..close]
}

#[test]
fn a_content_row_links_into_another_view_without_the_reading_state() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&presenter());
    let href = fx.landing("/0002/v3", "c.xml", "c1", "");
    assert_eq!(
        inner(&html, "to_c"),
        content_link("datei-link-content", &href, "c one"),
        "{html}"
    );
}

#[test]
fn a_link_into_another_unit_of_the_painted_view_carries_the_reading_state() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&presenter());
    // `next` names its own file: `a.xml#a2p`.
    let href = fx.landing("/0002/v1", "a.xml", "a2p", "&amp;hide-slot=side");
    assert_eq!(
        inner(&html, "next"),
        content_link("datei-link-content", &href, "next"),
        "{html}"
    );
}

#[test]
fn a_target_the_page_holds_is_linked_as_a_fragment() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&presenter());
    let href = format!("#{}", fx.durable("a.xml", "a1p"));
    assert_eq!(
        inner(&html, "here"),
        content_link("datei-link-content", &href, "here"),
        "{html}"
    );
}

#[test]
fn a_number_row_to_a_target_in_another_view_links_its_content() {
    let mut fx = fixture(NUMBER_ROWS);
    let html = fx.render(&presenter());
    let href = fx.landing("/0002/v3", "c.xml", "c1", "");
    assert_eq!(
        inner(&html, "to_c"),
        content_link("datei-link-content", &href, "c one"),
        "{html}"
    );
}

#[test]
fn a_web_address_opens_in_a_new_tab_and_a_mail_address_in_place() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&presenter());
    assert_eq!(
        inner(&html, "web"),
        r##"<a class="datei-link-content datei-link-external" href="https://example.org/a?b=1&amp;c=2" target="_blank" rel="noopener noreferrer">web</a>"##,
        "{html}"
    );
    assert_eq!(
        inner(&html, "mail"),
        content_link("datei-link-content datei-link-external", "mailto:info@example.org", "mail"),
        "{html}"
    );
    // One URL named twice is one destination.
    assert_eq!(
        inner(&html, "twice"),
        r##"<a class="datei-link-content datei-link-external" href="https://example.org/x" target="_blank" rel="noopener noreferrer">twice</a>"##,
        "{html}"
    );
}

#[test]
fn the_preview_links_through_its_own_route_into_every_view() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&EntityLinks::preview("0002"));
    let v3 = format!("/0002/view/{}/preview", fx.views.v3.0);
    let to_c = fx.landing(&v3, "c.xml", "c1", "");
    assert_eq!(
        inner(&html, "to_c"),
        content_link("datei-link-content", &to_c, "c one"),
        "{html}"
    );
    // `v4`, which the presenter does not publish, holds the front of B.
    let v4 = format!("/0002/view/{}/preview", fx.views.v4.0);
    let to_b_front = fx.landing(&v4, "b.xml", "b_front", "");
    assert_eq!(
        inner(&html, "to_b_front"),
        content_link("datei-link-content", &to_b_front, "front of b"),
        "{html}"
    );
}

/// What the `ref` with `xml_id` holds when it opens a popover: the trigger
/// around its content and the popover, with the popover's id written `P`.
fn popover_of(html: &str, xml_id: &str) -> String {
    let inner = inner(html, xml_id);
    let at = inner
        .find(r#"popovertarget=""#)
        .unwrap_or_else(|| panic!("{xml_id} opens no popover: {inner}"))
        + r#"popovertarget=""#.len();
    let id = &inner[at..at + inner[at..].find('"').expect("id end")];
    inner.replace(&format!(r#""{id}""#), r#""P""#)
}

/// The trigger around `text` and the popover listing `entries`.
fn popover(text: &str, entries: &[String]) -> String {
    format!(
        r#"<button type="button" class="datei-link-trigger" popovertarget="P">{text}</button><span popover class="datei-link-popover" id="P">{}</span>"#,
        entries.concat()
    )
}

/// A popover entry into the edition.
fn entry(href: &str, label: &str) -> String {
    format!(r#"<a href="{href}">{label}</a>"#)
}

/// A sign row for `ref`s, the sign at `at`.
fn sign_rows(at: &str) -> String {
    format!(
        r##"[{{"selector":"tei-ref","entry":{{"type":"pointer"}},"link":{{"type":"sign","at":"{at}","text":"→","label":"Go"}}}}]"##
    )
}

/// The sign link to `href`.
fn sign_link(href: &str) -> String {
    format!(r#"<a class="datei-link-sign" href="{href}" aria-label="Go">→</a>"#)
}

/// The sign trigger opening the popover listing `entries`, its id written
/// `P`.
fn sign_popover(entries: &[String]) -> String {
    format!(
        r#"<button type="button" class="datei-link-trigger datei-link-sign" popovertarget="P" aria-label="Go">→</button><span popover class="datei-link-popover" id="P">{}</span>"#,
        entries.concat()
    )
}

#[test]
fn a_start_sign_links_before_the_content_into_another_view_or_opens_the_popover() {
    let mut fx = fixture(&sign_rows("start"));
    let html = fx.render(&presenter());
    let to_c = fx.landing("/0002/v3", "c.xml", "c1", "");
    assert_eq!(inner(&html, "to_c"), format!("{}c one", sign_link(&to_c)), "{html}");
    let v1 = fx.landing("/0002/v1", "b.xml", "b1", "&amp;hide-slot=side");
    let v2 = fx.landing("/0002/v2", "b.xml", "b1", "");
    let entries = [entry(&v1, "Erste: B eins"), entry(&v2, "Zweite: B eins")];
    assert_eq!(popover_of(&html, "to_b"), format!("{}b one", sign_popover(&entries)), "{html}");
}

#[test]
fn an_end_sign_links_after_the_content_to_the_page_or_opens_the_popover() {
    let mut fx = fixture(&sign_rows("end"));
    let html = fx.render(&presenter());
    let here = format!("#{}", fx.durable("a.xml", "a1p"));
    assert_eq!(inner(&html, "here"), format!("here{}", sign_link(&here)), "{html}");
    let v1 = fx.landing("/0002/v1", "b.xml", "b1", "&amp;hide-slot=side");
    let v2 = fx.landing("/0002/v2", "b.xml", "b1", "");
    let entries = [entry(&v1, "Erste: B eins"), entry(&v2, "Zweite: B eins")];
    assert_eq!(popover_of(&html, "to_b"), format!("b one{}", sign_popover(&entries)), "{html}");
}

#[test]
fn a_target_two_views_hold_opens_a_popover_with_an_entry_for_each() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&presenter());
    let v1 = fx.landing("/0002/v1", "b.xml", "b1", "&amp;hide-slot=side");
    let v2 = fx.landing("/0002/v2", "b.xml", "b1", "");
    assert_eq!(
        popover_of(&html, "to_b"),
        popover("b one", &[entry(&v1, "Erste: B eins"), entry(&v2, "Zweite: B eins")]),
        "{html}"
    );
}

#[test]
fn a_number_row_with_several_destinations_opens_a_popover() {
    let mut fx = fixture(NUMBER_ROWS);
    let html = fx.render(&presenter());
    let v1 = fx.landing("/0002/v1", "b.xml", "b1", "&amp;hide-slot=side");
    let v2 = fx.landing("/0002/v2", "b.xml", "b1", "");
    assert_eq!(
        popover_of(&html, "to_b"),
        popover("b one", &[entry(&v1, "Erste: B eins"), entry(&v2, "Zweite: B eins")]),
        "{html}"
    );
}

#[test]
fn destinations_all_in_the_painted_view_read_their_unit_labels() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&presenter());
    // `a1p` is on the page, in `v1`'s first unit; `a2p` in its second.
    let here = format!("#{}", fx.durable("a.xml", "a1p"));
    let next = fx.landing("/0002/v1", "a.xml", "a2p", "&amp;hide-slot=side");
    assert_eq!(
        popover_of(&html, "within"),
        popover("within", &[entry(&here, "A eins"), entry(&next, "A zwei")]),
        "{html}"
    );
}

#[test]
fn entries_that_would_read_the_same_add_their_unit_position() {
    let mut fx = fixture(CONTENT_ROWS);
    let (v1, v2) = (fx.views.v1, fx.views.v2);
    fx.db
        .with_lifecycle_tx(|tx| {
            // `B eins` loses its label in `v1`; `v2`'s units both read `B eins`.
            cross_links::label_units(tx.conn(), v1, &[Some("A eins"), Some("A zwei"), None, None])?;
            cross_links::label_units(tx.conn(), v2, &[Some("B eins"), Some("B eins")])
        })
        .expect("labels");
    let html = fx.render(&presenter());
    let carried = "&amp;hide-slot=side";
    let entries = [
        entry(&fx.landing("/0002/v1", "b.xml", "b1", carried), "Erste (3)"),
        entry(&fx.landing("/0002/v1", "b.xml", "b2", carried), "Erste (4)"),
        entry(&fx.landing("/0002/v2", "b.xml", "b1", ""), "Zweite: B eins (1)"),
        entry(&fx.landing("/0002/v2", "b.xml", "b2", ""), "Zweite: B eins (2)"),
    ];
    assert_eq!(popover_of(&html, "both_b"), popover("both b", &entries), "{html}");
}

#[test]
fn an_unlabelled_unit_reads_its_view_label_and_entries_sort_by_view_then_unit() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&presenter());
    let carried = "&amp;hide-slot=side";
    // `v1`'s unit holding `b2`, after the one holding `b1`, has no label.
    let entries = [
        entry(&fx.landing("/0002/v1", "b.xml", "b1", carried), "Erste: B eins"),
        entry(&fx.landing("/0002/v1", "b.xml", "b2", carried), "Erste"),
        entry(&fx.landing("/0002/v2", "b.xml", "b1", ""), "Zweite: B eins"),
        entry(&fx.landing("/0002/v2", "b.xml", "b2", ""), "Zweite: B zwei"),
    ];
    assert_eq!(popover_of(&html, "both_b"), popover("both b", &entries), "{html}");
}

#[test]
fn an_entry_on_the_page_is_an_ordinary_entry_and_a_url_follows_once() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&presenter());
    let here = format!("#{}", fx.durable("a.xml", "a1p"));
    let web = r#"<a class="datei-link-external" href="https://example.org/z" target="_blank" rel="noopener noreferrer">https://example.org/z</a>"#;
    assert_eq!(
        popover_of(&html, "out_and_here"),
        popover("out and here", &[entry(&here, "Erste: A eins"), web.to_string()]),
        "{html}"
    );
}

#[test]
fn every_trigger_on_the_page_opens_its_own_popover() {
    let mut fx = fixture(CONTENT_ROWS);
    let html = fx.render(&presenter());
    let targets: Vec<&str> = html
        .split(r#"popovertarget=""#)
        .skip(1)
        .map(|part| &part[..part.find('"').expect("id end")])
        .collect();
    let mut ids: Vec<&str> = html
        .split(r#"<span popover class="datei-link-popover" id=""#)
        .skip(1)
        .map(|part| &part[..part.find('"').expect("id end")])
        .collect();
    // `to_b`, `mixed`, `within`, `both_b` and `out_and_here`.
    assert_eq!(targets.len(), 5, "{html}");
    assert_eq!(ids, targets, "{html}");
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 5, "{html}");
}

/// A `ptr` row linking its content.
const PTR_ROWS: &str = r##"[{"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"content"}}]"##;

#[test]
fn an_empty_ptr_renders_the_markup_every_seeded_link_rule_matches() {
    let mut fx = fixture(PTR_ROWS);
    let view = fx.views.v1;
    let selectors: Vec<String> = fx
        .db
        .with_lifecycle_tx(|tx| {
            seed_reference_link_rows(tx.conn(), view)?;
            let rows = view_edited_styles::list_for_element(tx.conn(), view, REFERENCE_LINK_GROUP)?;
            Ok(rows.into_iter().map(|r| r.selector).collect())
        })
        .expect("seed");
    let html = fx.render(&presenter());
    // `app_next` points into the next unit, `app_b1` at a paragraph two
    // views hold.
    let href = fx.landing("/0002/v1", "a.xml", "a2p", "&amp;hide-slot=side");
    assert_eq!(
        inner_of(&html, "ptr", "app_next"),
        content_link("datei-link-content", &href, ""),
        "{html}"
    );
    assert!(
        inner_of(&html, "ptr", "app_b1")
            .starts_with(r#"<button type="button" class="datei-link-trigger" popovertarget=""#),
        "{html}"
    );

    let doc = scraper::Html::parse_fragment(&html);
    let parse = |s: &str| scraper::Selector::parse(s).expect("selector");
    // A `::before` rule decorates what its selector without the
    // pseudo-element matches.
    let arrow = selectors
        .iter()
        .find_map(|s| s.strip_suffix("::before"))
        .expect("an arrow rule");
    let arrow = parse(arrow);
    for (xml_id, link) in [("app_next", "a"), ("app_b1", "button")] {
        let link = doc
            .select(&parse(&format!(r#"[data-xml-id="{xml_id}"] > {link}"#)))
            .next()
            .expect("link rendered");
        assert!(arrow.matches(&link), "{xml_id}: {html}");
    }
    for selector in selectors.iter().filter(|s| !s.ends_with("::before")) {
        assert!(doc.select(&parse(selector)).next().is_some(), "{selector}: {html}");
    }
}

impl Fx {
    /// `view`'s reference rows.
    fn set_rows(&mut self, view: ViewId, rows: &str) {
        self.db
            .with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &ViewConfigKey::LinksReferences, &rows.into()))
            .expect("rows");
    }
}

/// A `ptr` row linking back at the end.
const PTR_BACK_ROWS: &str = r##"[{"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩","label":"Back"}}]"##;

/// The back-link to `href`.
fn back_link(href: &str, text: &str) -> String {
    format!(r#"<a class="datei-link-back" role="doc-backlink" href="{href}" aria-label="Back">{text}</a>"#)
}

#[test]
fn an_entry_in_another_view_links_back_to_its_reference() {
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, PTR_BACK_ROWS);
    let html = fx.render_unit(v2, 0, &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_b1", "");
    assert_eq!(inner_of(&html, "p", "b1"), format!("B one{}", back_link(&href, "↩")), "{html}");
}

#[test]
fn placeholders_read_each_link_from_its_host() {
    let mut fx = fixture(
        r##"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"sign","at":"end","text":"[{@xml:id}]","label":"Go to {@target}"}}]"##,
    );
    let v2 = fx.views.v2;
    fx.set_rows(
        v2,
        r##"[{"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩ {@xml:id}","label":"Back to {@xml:id} {@n}"}}]"##,
    );

    let html = fx.render(&presenter());
    let here = format!("#{}", fx.durable("a.xml", "a1p"));
    assert_eq!(
        inner(&html, "here"),
        format!(r#"here<a class="datei-link-sign" href="{here}" aria-label="Go to #a1p">[here]</a>"#),
        "{html}"
    );

    let html = fx.render_unit(v2, 0, &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_b1", "");
    assert_eq!(
        inner_of(&html, "p", "b1"),
        format!(
            r#"B one<a class="datei-link-back" role="doc-backlink" href="{href}" aria-label="Back to b1">↩ b1</a>"#
        ),
        "{html}"
    );
}

#[test]
fn an_entry_in_the_next_unit_links_back_with_the_reading_state() {
    let mut fx = fixture(PTR_BACK_ROWS);
    let html = fx.render_unit(fx.views.v1, 1, &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_next", "&amp;hide-slot=side");
    assert_eq!(
        inner_of(&html, "p", "a2p"),
        format!("second unit of A{}", back_link(&href, "↩")),
        "{html}"
    );
}

#[test]
fn an_entry_with_two_referrers_opens_a_popover_listing_them() {
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, PTR_BACK_ROWS);
    let html = fx.render_unit(v2, 1, &presenter());
    let in_c = fx.landing("/0002/v3", "c.xml", "c_app_b2", "");
    let in_a = fx.landing("/0002/v1", "a.xml", "app_b2", "");
    let inner = inner_of(&html, "p", "b2");
    let at = inner.find(r#"popovertarget=""#).expect("trigger") + r#"popovertarget=""#.len();
    let id = &inner[at..at + inner[at..].find('"').expect("id end")];
    assert_eq!(
        inner.replace(&format!(r#""{id}""#), r#""P""#),
        format!(
            r#"B two<button type="button" class="datei-link-trigger datei-link-back" popovertarget="P" aria-label="Back">↩</button><span popover class="datei-link-popover" id="P">{}{}</span>"#,
            entry(&in_c, "Dritte"),
            entry(&in_a, "Erste: A eins"),
        ),
        "{html}"
    );
}

#[test]
fn referrers_in_one_unit_read_their_ordinal_in_document_order() {
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(
        v2,
        r##"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩","label":"Back"}},{"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩","label":"Back"}}]"##,
    );
    let html = fx.render_unit(v2, 0, &presenter());
    // `to_b`, `both_b` and `app_b1` all sit in `v1`'s first unit.
    let entries: Vec<String> = ["to_b", "both_b", "app_b1"]
        .into_iter()
        .zip(1..)
        .map(|(id, k)| entry(&fx.landing("/0002/v1", "a.xml", id, ""), &format!("Erste: A eins {k}")))
        .collect();
    let inner = inner_of(&html, "p", "b1");
    let at = inner.find(r#"popovertarget=""#).expect("trigger") + r#"popovertarget=""#.len();
    let id = &inner[at..at + inner[at..].find('"').expect("id end")];
    assert_eq!(
        inner.replace(&format!(r#""{id}""#), r#""P""#),
        format!(
            r#"B one<button type="button" class="datei-link-trigger datei-link-back" popovertarget="P" aria-label="Back">↩</button><span popover class="datei-link-popover" id="P">{}</span>"#,
            entries.concat(),
        ),
        "{html}"
    );
}

#[test]
fn an_id_rule_entry_links_back_to_its_anchor_in_another_unit() {
    let mut fx = fixture(
        r##"[{"selector":"tei-anchor","entry":{"type":"id_rule","pattern":"^(m\\d+)$","replacement":"${1}_note"},"link":{"type":"content"},"back_link":{"at":"start","text":"^","label":"Back"}}]"##,
    );
    let html = fx.render_unit(fx.views.v1, 1, &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "m1", "&amp;hide-slot=side");
    assert_eq!(
        inner_of(&html, "note", "m1_note"),
        format!("{}on m1", back_link(&href, "^")),
        "{html}"
    );
}

impl Fx {
    /// A table slot beside `v1`'s `main`, one cell per paragraph of the
    /// unit for each of its rows: `node` paints the paragraph, `linked`
    /// paints it as the text of a link to `liste`.
    fn add_table(&mut self) {
        self.add_table_when("true");
    }

    /// [`Self::add_table`] with `condition` on the `node` row.
    fn add_table_when(&mut self, condition: &str) {
        let v1 = self.views.v1;
        self.db
            .with_lifecycle_tx(|tx| {
                let conn = tx.conn();
                let table = dt_tables::create_table(conn, v1, "liste")?;
                let row = |name: &str, value: &str| DtRowDef {
                    name: name.into(),
                    picker_element: "p".into(),
                    filter_json: None,
                    condition: if name == "node" { condition } else { "true" }.into(),
                    style_json: None,
                    level: None,
                    cells: vec![DtCellDef {
                        condition: "true".into(),
                        value_json: Some(value.into()),
                        style_json: None,
                    }],
                };
                dt_tables::save_definition(
                    conn,
                    table,
                    &DtTableDef {
                        name: "liste".into(),
                        containment_path: None,
                        file_ids_json: DtFileSelection::All.to_json(),
                        restrict_to_current_chunk: true,
                        condition: "true".into(),
                        style_json: None,
                        rows: vec![
                            row("node", r#"[{"type":"node"}]"#),
                            row(
                                "linked",
                                r#"[{"type":"link","href":[{"type":"text","value":"liste"}],"text":[{"type":"node"}]}]"#,
                            ),
                        ],
                    },
                )?;
                let slot = page_setup::create_slot(
                    conn,
                    v1,
                    "liste",
                    SlotKind::Table,
                    page_setup::SlotFlags::default(),
                    "",
                    None,
                )?;
                page_setup::set_slot_kind(conn, slot, SlotKind::Table, Some(table))?;
                let item = page_setup::insert_item_in_row(conn, v1, 0, InsertPosition::Right)?;
                page_setup::bind_item_to_slot(conn, item, Some(slot))
            })
            .expect("table");
    }
}

/// The first row of `class`, from its start tag to its end tag: the first
/// `</div>`, since a row's cells are `<span>`s.
fn row_html<'a>(html: &'a str, class: &str) -> &'a str {
    let at = html
        .find(&format!(r#"class="datei-table-row {class}""#))
        .unwrap_or_else(|| panic!("{class} not painted: {html}"));
    let end = html[at..].find("</div>").expect("row end") + at;
    &html[at..end]
}

#[test]
fn a_table_node_part_links_a_matched_element_as_the_text_does() {
    let mut fx = fixture(CONTENT_ROWS);
    fx.add_table();
    let html = fx.render(&presenter());
    let cell = row_html(&html, "datei-table-row-node");
    let href = fx.landing("/0002/v3", "c.xml", "c1", "");
    assert_eq!(
        inner(cell, "to_c"),
        content_link("datei-link-content", &href, "c one"),
        "{html}"
    );
    // An external target links alike in the text and in the table cell.
    let web = r##"<a class="datei-link-content datei-link-external" href="https://example.org/a?b=1&amp;c=2" target="_blank" rel="noopener noreferrer">web</a>"##;
    assert_eq!(inner(&html, "web"), web, "{html}");
    assert_eq!(inner(cell, "web"), web, "{html}");
    // The cell's popover has an id of its own, though it lists the same
    // entries as the text's.
    let opens = |part: &str| {
        let key = r#"popovertarget=""#;
        let at = part.find(key).expect("trigger") + key.len();
        part[at..at + part[at..].find('"').expect("id end")].to_string()
    };
    let (text_popover, cell_popover) = (opens(inner(&html, "to_b")), opens(inner(cell, "to_b")));
    assert_ne!(text_popover, cell_popover, "{html}");
    assert!(
        inner(cell, "to_b").contains(&format!(r#"<span popover class="datei-link-popover" id="{cell_popover}">"#)),
        "{html}"
    );
}

#[test]
fn a_table_link_part_paints_the_element_as_text_inside_its_own_link() {
    let mut fx = fixture(CONTENT_ROWS);
    fx.add_table();
    let html = fx.render(&presenter());
    let cell = row_html(&html, "datei-table-row-linked");
    let link = &cell[cell.find("<datei-link>").expect("the cell's link")..];
    assert!(link.starts_with(r#"<datei-link><a href="liste"><tei-p"#), "{html}");
    assert_eq!(inner(link, "to_c"), "c one", "{html}");
}

impl Fx {
    /// `v5` with the fixture's driving file loaded and its window painted
    /// in a file-driven slot.
    fn add_window(&mut self) {
        self.add_windows(cross_links::DRIVING);
    }

    /// [`Self::add_window`] with the driving file `driving`.
    fn add_windows(&mut self, driving: &str) {
        let v5 = self.views.v5;
        self.db
            .with_lifecycle_tx(|tx| {
                let conn = tx.conn();
                driving_file::load(conn, v5, "d.xml", driving)?;
                page_setup::seed_default(conn, v5)?;
                let slot = page_setup::create_slot(
                    conn,
                    v5,
                    "window",
                    SlotKind::FileDriven,
                    page_setup::SlotFlags::default(),
                    "text",
                    None,
                )?;
                let item = page_setup::list_grid_items(conn, v5)?[0].id;
                page_setup::bind_item_to_slot(conn, item, Some(slot))
            })
            .expect("file-driven slot");
    }
}

#[test]
fn a_file_driven_cell_links_a_matched_element() {
    let mut fx = fixture(CONTENT_ROWS);
    let v5 = fx.views.v5;
    fx.set_rows(v5, CONTENT_ROWS);
    fx.add_window();
    let html = fx.render_unit(v5, 0, &presenter());
    let href = fx.landing("/0002/v3", "c.xml", "c1", "");
    assert_eq!(
        inner(&html, "to_c"),
        content_link("datei-link-content", &href, "c one"),
        "{html}"
    );
}

/// The presenter serving the fixture's published views.
async fn serve(fx: Fx) -> (axum::Router, TempDir) {
    let Fx { dir, mut db, .. } = fx;
    support::mark_published(&mut db, &support::shortcode("0002"), &PUBLISHED);
    db.close().expect("close");
    let state = crate::support::state(
        dir.path(),
        HashMap::from([(support::shortcode("0002"), "Links".into())]),
        Default::default(),
    )
    .await
    .expect("state");
    (crate::support::mount(Arc::new(state)), dir)
}

async fn get(router: &axum::Router, uri: &str) -> String {
    let (status, body) = request(router, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}");
    body
}

/// The status and body `uri` answers with.
async fn request(router: &axum::Router, uri: &str) -> (StatusCode, String) {
    let resp = router
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn following_a_link_opens_the_unit_holding_the_target() {
    let mut fx = fixture(CONTENT_ROWS);
    // `a2p` is in `v1`'s next unit, `c1` in `v3`, a view without chunks.
    let targets: Vec<(&str, String)> = [("next", "a.xml", "a2p"), ("to_c", "c.xml", "c1")]
        .into_iter()
        .map(|(reference, path, xml_id)| {
            let id = fx
                .db
                .with_lifecycle_tx(|tx| Ok(cross_links::durable_id(tx.conn(), path, xml_id)))
                .expect("durable id");
            (reference, id)
        })
        .collect();
    let (router, _dir) = serve(fx).await;
    let first = get(&router, "/0002/v1").await;
    for (reference, id) in targets {
        let href = support::follow::link_target(&first, &format!(r#"[data-xml-id="{reference}"] > a"#));
        let page = get(&router, &href).await;
        assert!(page.contains(&format!(r#" id="{id}""#)), "{reference}: {page}");
    }
}

/// Reference rows for every linking element of the fixture, each linking
/// back: `ref`s link their content, `ptr`s a sign, an `anchor` the note its
/// id names.
const ALL_ROWS: &str = r##"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩","label":"Back"}},{"selector":"tei-ptr","entry":{"type":"pointer"},"link":{"type":"sign","at":"start","text":"*","label":"Go"}},{"selector":"tei-anchor","entry":{"type":"id_rule","pattern":"^(m\\d+)$","replacement":"${1}_note"},"link":{"type":"content"},"back_link":{"at":"start","text":"^","label":"Back"}}]"##;

/// The `href` of every link into the edition on `page`: content links,
/// numbers, signs, back-links and popover entries.
fn edition_hrefs(page: &str) -> Vec<String> {
    let doc = scraper::Html::parse_document(page);
    let links = scraper::Selector::parse(
        ".datei-link-content, .datei-link-number, a.datei-link-sign, a.datei-link-back, \
         .datei-link-popover > a",
    )
    .expect("selector");
    doc.select(&links)
        .filter(|a| !a.value().classes().any(|c| c == "datei-link-external"))
        .map(|a| a.value().attr("href").expect("href").to_owned())
        .collect()
}

#[tokio::test]
async fn every_link_on_every_unit_of_every_published_view_lands_on_its_target() {
    let mut fx = fixture(ALL_ROWS);
    for view in [fx.views.v2, fx.views.v3, fx.views.v5] {
        fx.set_rows(view, ALL_ROWS);
    }
    fx.add_window();
    let (router, _dir) = serve(fx).await;
    let mut followed = 0;
    for view in PUBLISHED {
        let mut n = 0;
        loop {
            assert!(n < 20, "{view}: no 404 past its units");
            let uri = format!("/0002/{view}/chunk/{n}");
            let (status, page) = request(&router, &uri).await;
            if status == StatusCode::NOT_FOUND && n > 0 {
                break;
            }
            assert_eq!(status, StatusCode::OK, "{uri}");
            for href in edition_hrefs(&page) {
                let (address, fragment) = href.split_once('#').expect("fragment");
                let id = urlencoding::decode(fragment).expect("utf-8");
                let landed = if address.is_empty() {
                    page.clone()
                } else {
                    get(&router, address).await
                };
                assert!(
                    landed.contains(&format!(r#" id="{id}""#)),
                    "{uri}: {href} lands on a page without its target"
                );
                followed += 1;
            }
            n += 1;
        }
    }
    assert!(followed > 0, "no link followed");
}

// ---------------------------------------------------------------------------
// A row's condition
// ---------------------------------------------------------------------------

const ON: &str = r#"param("datei-x") == "on""#;

/// A checkbox toggle `x` on `views`: its states are `off` and `on`.
fn define_toggle(fx: &mut Fx, views: &[ViewId]) {
    let option = |name: &str| ToggleOption::new(name, name);
    define_toggles(fx, views, vec![option("on")], None);
}

/// A select toggle `x` on `views`: its states are `on`, its default, and
/// `plain`.
fn define_toggle_starting_on(fx: &mut Fx, views: &[ViewId]) {
    let option = |name: &str| ToggleOption::new(name, name);
    define_toggles(fx, views, vec![option("on"), option("plain")], Some("on".into()));
}

/// Toggle `x` on `views` with `options`, starting in `default`.
fn define_toggles(fx: &mut Fx, views: &[ViewId], options: Vec<ToggleOption>, default: Option<String>) {
    let toggles =
        serde_json::to_string(&[Toggle { name: "x".into(), label: "X".into(), options, default }]).expect("toggles");
    for view in views {
        fx.db
            .with_lifecycle_tx(|tx| {
                view_config::set::<String>(tx, *view, &ViewConfigKey::ViewToggles, &toggles.clone())
            })
            .expect("toggles");
    }
}

/// `rows` with `condition` on each.
fn with_condition(rows: &str, condition: &str) -> String {
    let mut rows: serde_json::Value = serde_json::from_str(rows).expect("rows");
    for row in rows.as_array_mut().expect("list") {
        row["condition"] = condition.into();
    }
    rows.to_string()
}

/// A `ref` pointer row with `link`, held where `condition` holds.
fn ref_row(link: serde_json::Value, condition: &str) -> serde_json::Value {
    serde_json::json!({
        "selector": "tei-ref",
        "entry": {"type": "pointer"},
        "link": link,
        "condition": condition,
    })
}

fn content() -> serde_json::Value {
    serde_json::json!({"type": "content"})
}

fn sign() -> serde_json::Value {
    serde_json::json!({"type": "sign", "at": "start", "text": "→", "label": "Go"})
}

impl Fx {
    /// `view`'s unit at `position` with toggle `x` in `state`, resolved as
    /// the presenter and the preview resolve it.
    fn render_state(&mut self, view: ViewId, state: &str, links: &EntityLinks) -> String {
        self.render_unit_state(view, 0, state, links)
    }

    /// `view`'s unit at `position` with toggle `x` in `state`.
    fn render_unit_state(&mut self, view: ViewId, position: usize, state: &str, links: &EntityLinks) -> String {
        let query = HashMap::from([
            ("hide-slot".to_string(), "side".to_string()),
            ("datei-x".to_string(), state.to_string()),
        ]);
        let carried = self.db.carried_query(view, &query).expect("carried");
        let params = carried.overlay(&RequestParams::from_query_map(&query));
        self.db
            .with_lifecycle_tx(|tx| {
                render_html_for_chunk_with_links(
                    &datei_web::ReadHandle::new(tx.conn()),
                    view,
                    position,
                    &[],
                    &HighlightSpec::default(),
                    &params,
                    None,
                    links,
                )
            })
            .expect("render")
    }
}

#[test]
fn a_toggle_switches_a_row_off_for_its_references() {
    let rows = serde_json::Value::Array(vec![ref_row(content(), ON)]).to_string();
    let mut fx = fixture(&rows);
    let v1 = fx.views.v1;
    define_toggle(&mut fx, &[v1]);
    let off = fx.render_state(v1, "off", &presenter());
    assert_eq!(inner(&off, "to_c"), "c one", "{off}");
    let on = fx.render_state(v1, "on", &presenter());
    let href = fx.landing("/0002/v3", "c.xml", "c1", "");
    assert_eq!(inner(&on, "to_c"), content_link("datei-link-content", &href, "c one"), "{on}");
}

#[test]
fn a_row_whose_condition_fails_lets_the_next_row_apply() {
    let rows = serde_json::Value::Array(vec![ref_row(sign(), ON), ref_row(content(), "true")]).to_string();
    let mut fx = fixture(&rows);
    let v1 = fx.views.v1;
    define_toggle(&mut fx, &[v1]);
    let href = fx.landing("/0002/v3", "c.xml", "c1", "");
    let off = fx.render_state(v1, "off", &presenter());
    assert_eq!(inner(&off, "to_c"), content_link("datei-link-content", &href, "c one"), "{off}");
    let on = fx.render_state(v1, "on", &presenter());
    assert_eq!(inner(&on, "to_c"), format!("{}c one", sign_link(&href)), "{on}");
}

const A1P: &str = r#"entryAttr("xml:id") == "a1p""#;

#[test]
fn a_destination_one_row_fails_for_is_not_taken_by_the_next_row() {
    let rows = serde_json::Value::Array(vec![ref_row(content(), A1P), ref_row(sign(), "true")]).to_string();
    let mut fx = fixture(&rows);
    let html = fx.render(&presenter());
    // `within` points at `a1p` on the page and `a2p` in the next unit: the
    // first row keeps `a1p` alone and the second does not take `a2p`.
    let here = format!("#{}", fx.durable("a.xml", "a1p"));
    assert_eq!(
        inner(&html, "within"),
        content_link("datei-link-content", &here, "within"),
        "{html}"
    );
    // `next` points at `a2p` alone: the first row holds for none, so the
    // second decides it.
    let a2p = fx.landing("/0002/v1", "a.xml", "a2p", "&amp;hide-slot=side");
    assert_eq!(inner(&html, "next"), format!("{}next", sign_link(&a2p)), "{html}");
}

#[test]
fn references_no_row_holds_for_render_as_plain_text() {
    let mut fx = fixture(ALL_ROWS);
    let linked = fx.render(&presenter());
    let href = fx.landing("/0002/v3", "c.xml", "c1", "");
    assert_eq!(
        inner(&linked, "to_c"),
        content_link("datei-link-content", &href, "c one"),
        "{linked}"
    );
    fx.set_rows(fx.views.v1, &with_condition(ALL_ROWS, "false"));
    let html = fx.render(&presenter());
    fx.set_rows(fx.views.v1, "[]");
    let plain = fx.render(&presenter());
    assert_eq!(html, plain);
}

#[test]
fn a_condition_filtering_one_destination_turns_a_popover_into_a_plain_link() {
    let mut fx = fixture(CONTENT_ROWS);
    let popover = fx.render(&presenter());
    assert!(inner(&popover, "within").contains("popovertarget"), "{popover}");
    let rows = serde_json::Value::Array(vec![ref_row(content(), A1P)]).to_string();
    fx.set_rows(fx.views.v1, &rows);
    let html = fx.render(&presenter());
    let here = format!("#{}", fx.durable("a.xml", "a1p"));
    assert_eq!(
        inner(&html, "within"),
        content_link("datei-link-content", &here, "within"),
        "{html}"
    );
}

#[test]
fn rows_without_a_condition_decide_as_a_row_holding_everywhere_does() {
    let mut fx = fixture(ALL_ROWS);
    let absent = fx.render(&presenter());
    fx.set_rows(fx.views.v1, &with_condition(ALL_ROWS, "true"));
    let always = fx.render(&presenter());
    assert_eq!(absent, always);
}

#[test]
fn a_reference_without_a_destination_is_tested_once_without_an_entry() {
    // The `pointer` row finds nothing for the `anchor` `m1`; the `id_rule`
    // row finds `m1_note` in the next unit.
    let anchor = |entry: serde_json::Value, condition: &str| {
        serde_json::json!({
            "selector": "tei-anchor",
            "entry": entry,
            "link": sign(),
            "condition": condition,
        })
    };
    let id_rule = serde_json::json!({
        "type": "id_rule", "pattern": "^(m\\d+)$", "replacement": "${1}_note"
    });
    let pointer = serde_json::json!({"type": "pointer"});
    let rows = |condition: &str| {
        serde_json::Value::Array(vec![anchor(pointer.clone(), condition), anchor(id_rule.clone(), "true")]).to_string()
    };
    let mut fx = fixture(&rows(ON));
    let v1 = fx.views.v1;
    define_toggle(&mut fx, &[v1]);
    // The first row fails: the second decides with its `m1_note`.
    let off = fx.render_state(v1, "off", &presenter());
    let note = fx.landing("/0002/v1", "a.xml", "m1_note", "&amp;hide-slot=side");
    assert_eq!(inner_of(&off, "anchor", "m1"), sign_link(&note), "{off}");
    // The first row holds and decides, with nothing to link.
    let on = fx.render_state(v1, "on", &presenter());
    assert_eq!(inner_of(&on, "anchor", "m1"), "", "{on}");
    // `entryAttr` reads "" without an entry.
    fx.set_rows(v1, &rows(r#"entryAttr("type") == """#));
    let html = fx.render(&presenter());
    assert_eq!(inner_of(&html, "anchor", "m1"), "", "{html}");
}

#[test]
fn an_entry_test_is_false_for_an_external_destination_and_true_for_a_node_in_another_unit() {
    let in_a1 = r#"hasAncestor("entry", "div", "xml:id", "a1")"#;
    let in_a2 = r#"hasAncestor("entry", "div", "xml:id", "a2")"#;
    let rows = |condition: &str| serde_json::Value::Array(vec![ref_row(content(), condition)]).to_string();
    let mut fx = fixture(&rows(in_a1));
    let html = fx.render(&presenter());
    assert_eq!(inner(&html, "web"), "web", "{html}");
    let here = format!("#{}", fx.durable("a.xml", "a1p"));
    assert_eq!(
        inner(&html, "here"),
        content_link("datei-link-content", &here, "here"),
        "{html}"
    );
    // `next`'s `a2p` lies in the next unit of the painted view.
    fx.set_rows(fx.views.v1, &rows(in_a2));
    let html = fx.render(&presenter());
    let a2p = fx.landing("/0002/v1", "a.xml", "a2p", "&amp;hide-slot=side");
    assert_eq!(inner(&html, "next"), content_link("datei-link-content", &a2p, "next"), "{html}");
}

#[test]
fn a_reference_and_a_table_condition_on_one_toggle_agree_in_every_state() {
    let rows = serde_json::Value::Array(vec![ref_row(content(), ON)]).to_string();
    let mut fx = fixture(&rows);
    let v1 = fx.views.v1;
    define_toggle(&mut fx, &[v1]);
    fx.add_table_when(ON);
    for state in ["off", "on"] {
        let html = fx.render_state(v1, state, &presenter());
        let painted = html.contains(r#"class="datei-table-row datei-table-row-node""#);
        let linked = inner(&html, "to_c") != "c one";
        assert_eq!(painted, linked, "{state}: {html}");
        assert_eq!(painted, state == "on", "{state}: {html}");
    }
}

#[test]
fn a_table_node_part_drops_the_link_of_a_row_that_does_not_hold() {
    let rows = serde_json::Value::Array(vec![ref_row(content(), ON)]).to_string();
    let mut fx = fixture(&rows);
    let v1 = fx.views.v1;
    define_toggle(&mut fx, &[v1]);
    fx.add_table();
    let off = fx.render_state(v1, "off", &presenter());
    assert_eq!(inner(row_html(&off, "datei-table-row-node"), "to_c"), "c one", "{off}");
    let on = fx.render_state(v1, "on", &presenter());
    let href = fx.landing("/0002/v3", "c.xml", "c1", "");
    assert_eq!(
        inner(row_html(&on, "datei-table-row-node"), "to_c"),
        content_link("datei-link-content", &href, "c one"),
        "{on}"
    );
}

#[test]
fn a_file_driven_cell_drops_the_link_of_a_row_that_does_not_hold() {
    let rows = serde_json::Value::Array(vec![ref_row(content(), ON)]).to_string();
    let mut fx = fixture(&rows);
    let v5 = fx.views.v5;
    fx.set_rows(v5, &rows);
    define_toggle(&mut fx, &[v5]);
    fx.add_window();
    let off = fx.render_state(v5, "off", &presenter());
    assert_eq!(inner(&off, "to_c"), "c one", "{off}");
    let on = fx.render_state(v5, "on", &presenter());
    let href = fx.landing("/0002/v3", "c.xml", "c1", "");
    assert_eq!(inner(&on, "to_c"), content_link("datei-link-content", &href, "c one"), "{on}");
}

#[test]
fn a_stored_condition_that_does_not_compile_refuses_the_render_naming_its_row() {
    let rows = serde_json::Value::Array(vec![ref_row(content(), "true"), ref_row(content(), "param(")]).to_string();
    let mut fx = fixture("[]");
    let v1 = fx.views.v1;
    fx.db
        .with_lifecycle_tx(|tx| {
            tx.conn().execute(
                "INSERT INTO view_config (view_id, key, value) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (view_id, key) DO UPDATE SET value = excluded.value",
                rusqlite::params![v1.0, ViewConfigKey::LinksReferences.to_dotted(), rows],
            )?;
            Ok(())
        })
        .expect("stored rows");
    let err = fx
        .db
        .with_lifecycle_tx(|tx| {
            render_html_for_chunk_with_links(
                &datei_web::ReadHandle::new(tx.conn()),
                v1,
                0,
                &[],
                &HighlightSpec::default(),
                &RequestParams::default(),
                None,
                &presenter(),
            )
        })
        .expect_err("refused");
    let message = err.to_string();
    assert!(message.contains("reference row 1: invalid condition"), "{message}");
}

// ---------------------------------------------------------------------------
// A row's condition on a back-link outside the unit
// ---------------------------------------------------------------------------

/// A row for `selector` linking back at the end with `text`, held where
/// `condition` holds.
fn back_row(selector: &str, text: &str, condition: Option<&str>) -> serde_json::Value {
    let mut row = serde_json::json!({
        "selector": selector,
        "entry": {"type": "pointer"},
        "link": content(),
        "back_link": {"at": "end", "text": text, "label": "Back"},
    });
    if let Some(condition) = condition {
        row["condition"] = condition.into();
    }
    row
}

#[test]
fn a_back_link_to_a_referrer_in_another_unit_of_the_view_follows_the_current_state() {
    let rows = serde_json::Value::Array(vec![back_row("tei-ptr", "↩", Some(ON))]).to_string();
    let mut fx = fixture(&rows);
    let v1 = fx.views.v1;
    define_toggle(&mut fx, &[v1]);
    // `app_next` in the first unit points at `a2p` in the second.
    let on = fx.render_unit_state(v1, 1, "on", &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_next", "&amp;hide-slot=side&amp;datei-x=on");
    assert_eq!(
        inner_of(&on, "p", "a2p"),
        format!("second unit of A{}", back_link(&href, "↩")),
        "{on}"
    );
    let off = fx.render_unit_state(v1, 1, "off", &presenter());
    assert_eq!(inner_of(&off, "p", "a2p"), "second unit of A", "{off}");
}

#[test]
fn a_back_link_to_a_referrer_in_another_view_follows_that_views_default_state() {
    let rows = serde_json::Value::Array(vec![back_row("tei-ptr", "↩", Some(ON))]).to_string();
    let mut fx = fixture(CONTENT_ROWS);
    let (v1, v2) = (fx.views.v1, fx.views.v2);
    fx.set_rows(v2, &rows);
    define_toggle(&mut fx, &[v2]);
    // `app_b1` in `v1` points at `b1` in `v2`'s first unit. `v1` has no
    // toggle yet, so it holds no `datei-x` and its row's condition fails.
    let on_here = fx.render_unit_state(v2, 0, "on", &presenter());
    assert_eq!(inner_of(&on_here, "p", "b1"), "B one", "{on_here}");

    // `v1` defines the toggle starting on, as `define_toggle` then
    // `define_toggle_starting_on` replaces it: its default state holds the row.
    define_toggle(&mut fx, &[v1]);
    define_toggle_starting_on(&mut fx, &[v1]);
    let off_here = fx.render_unit_state(v2, 0, "off", &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_b1", "");
    assert_eq!(
        inner_of(&off_here, "p", "b1"),
        format!("B one{}", back_link(&href, "↩")),
        "{off_here}"
    );
}

#[test]
fn a_referrer_whose_row_fails_is_not_listed_and_the_next_one_gives_the_back_link() {
    // `to_b` and `both_b` refer to `b1` before `app_b1` does.
    let rows =
        serde_json::Value::Array(vec![back_row("tei-ref", "R", Some(ON)), back_row("tei-ptr", "P", None)]).to_string();
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, &rows);
    define_toggle(&mut fx, &[v2]);
    let html = fx.render_unit_state(v2, 0, "on", &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_b1", "");
    assert_eq!(inner_of(&html, "p", "b1"), format!("B one{}", back_link(&href, "P")), "{html}");
}

#[test]
fn a_referrer_whose_first_row_fails_is_decided_by_a_later_row() {
    let rows = serde_json::Value::Array(vec![back_row("tei-ptr", "P1", Some(ON)), back_row("tei-ptr", "P2", None)])
        .to_string();
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, &rows);
    // `v1` has no toggle, so the first row's condition fails for `app_b1`.
    let html = fx.render_unit(v2, 0, &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_b1", "");
    assert_eq!(inner_of(&html, "p", "b1"), format!("B one{}", back_link(&href, "P2")), "{html}");
}

#[test]
fn a_referrer_is_listed_only_for_the_entries_its_condition_accepts() {
    let rows =
        serde_json::Value::Array(vec![back_row("tei-ptr", "↩", Some(r#"entryAttr("xml:id") == "b1""#))]).to_string();
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, &rows);
    let first = fx.render_unit(v2, 0, &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_b1", "");
    assert_eq!(
        inner_of(&first, "p", "b1"),
        format!("B one{}", back_link(&href, "↩")),
        "{first}"
    );
    let second = fx.render_unit(v2, 1, &presenter());
    assert_eq!(inner_of(&second, "p", "b2"), "B two", "{second}");
}

#[test]
fn a_referrers_condition_reads_the_file_the_referrer_is_in() {
    let rows = serde_json::Value::Array(vec![back_row("tei-ptr", "↩", Some(r#"file.name == "a.xml""#))]).to_string();
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, &rows);
    // `b2` is referred to from `a.xml` (`app_b2`) and `c.xml` (`c_app_b2`).
    let html = fx.render_unit(v2, 1, &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_b2", "");
    assert_eq!(inner_of(&html, "p", "b2"), format!("B two{}", back_link(&href, "↩")), "{html}");
}

#[test]
fn a_referrer_outside_the_unit_is_decided_by_its_own_pairs() {
    // `both_b` in `v1` points at `b1` and `b2`; `mixed` at `b2` (and at an
    // unresolved token and a URL); `to_b` at `b1`. The first row holds for
    // `both_b`'s pair with `b1`, so it decides `both_b` and keeps `b1` alone.
    let rows = serde_json::Value::Array(vec![
        back_row("tei-ref", "A", Some(r#"entryAttr("xml:id") == "b1""#)),
        back_row("tei-ref", "B", None),
    ])
    .to_string();
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, &rows);
    let second = fx.render_unit(v2, 1, &presenter());
    let mixed = fx.landing("/0002/v1", "a.xml", "mixed", "");
    assert_eq!(
        inner_of(&second, "p", "b2"),
        format!("B two{}", back_link(&mixed, "B")),
        "{second}"
    );
    let first = fx.render_unit(v2, 0, &presenter());
    let entries: Vec<String> = ["to_b", "both_b"]
        .into_iter()
        .zip(1..)
        .map(|(id, k)| entry(&fx.landing("/0002/v1", "a.xml", id, ""), &format!("Erste: A eins {k}")))
        .collect();
    let inner = inner_of(&first, "p", "b1");
    let at = inner.find(r#"popovertarget=""#).expect("trigger") + r#"popovertarget=""#.len();
    let id = &inner[at..at + inner[at..].find('"').expect("id end")];
    assert_eq!(
        inner.replace(&format!(r#""{id}""#), r#""P""#),
        format!(
            r#"B one<button type="button" class="datei-link-trigger datei-link-back" popovertarget="P" aria-label="Back">A</button><span popover class="datei-link-popover" id="P">{}</span>"#,
            entries.concat(),
        ),
        "{first}"
    );
}

#[test]
fn a_row_whose_lookup_does_not_yield_the_entry_and_whose_own_pair_fails_does_not_decide() {
    // The `id_rule` row names `a1p` for `app_b1`, whose pointer leads to
    // `b1`: its condition holds with `b1` as the entry, but not for its own
    // pair with `a1p`, so the `pointer` row decides `app_b1`.
    let id_rule = serde_json::json!({
        "selector": "tei-ptr",
        "entry": {"type": "id_rule", "pattern": "^app_b1$", "replacement": "a1p"},
        "link": content(),
        "condition": r#"entryAttr("xml:id") == "b1""#,
    });
    let rows = serde_json::Value::Array(vec![id_rule, back_row("tei-ptr", "P", None)]).to_string();
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, &rows);
    let html = fx.render_unit(v2, 0, &presenter());
    let href = fx.landing("/0002/v1", "a.xml", "app_b1", "");
    assert_eq!(inner_of(&html, "p", "b1"), format!("B one{}", back_link(&href, "P")), "{html}");
}

// ---------------------------------------------------------------------------
// Into a file-driven view
// ---------------------------------------------------------------------------

/// A driving file for `v5` with one window per `(id, label, target)`.
fn driving(windows: &[(&str, &str, &str)]) -> String {
    let groups: String = windows
        .iter()
        .map(|(id, label, target)| {
            format!(
                r##"<linkGrp type="alignment" xml:id="{id}" n="{label}" domains="#wA"><link xml:id="{id}.1" target="{target}"/></linkGrp>"##
            )
        })
        .collect();
    format!(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>D</title></titleStmt><sourceDesc><listWit><witness xml:id="wA"/></listWit></sourceDesc></fileDesc></teiHeader><standOff>{groups}</standOff></TEI>"##
    )
}

/// The presenter publishing `views` only.
fn presenter_of(views: &[&str]) -> EntityLinks {
    EntityLinks::presenter("/0002", views.iter().map(|s| s.to_string()).collect())
}

/// The address of the element with `xml_id` in `a.xml` in `v5`'s `window`.
fn in_window(fx: &mut Fx, window: &str, xml_id: &str, carried: &str) -> String {
    let id = fx.durable("a.xml", xml_id);
    format!("/0002/v5?w={window}{carried}#{id}")
}

/// What the `p` with `xml_id` holds, its back-link popover's id written `P`.
fn back_popover_of(html: &str, xml_id: &str) -> String {
    let inner = inner_of(html, "p", xml_id);
    let at = inner.find(r#"popovertarget=""#).expect("trigger") + r#"popovertarget=""#.len();
    let id = &inner[at..at + inner[at..].find('"').expect("id end")];
    inner.replace(&format!(r#""{id}""#), r#""P""#)
}

/// `text` followed by the back-link popover listing `entries`.
fn back_popover(text: &str, entries: &[String]) -> String {
    format!(
        r#"{text}<button type="button" class="datei-link-trigger datei-link-back" popovertarget="P" aria-label="Back">↩</button><span popover class="datei-link-popover" id="P">{}</span>"#,
        entries.concat()
    )
}

#[test]
fn an_entry_links_back_to_its_one_referrer_in_a_driven_window() {
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, PTR_BACK_ROWS);
    fx.add_windows(&driving(&[("w1", "One", "a.xml#app_b1")]));
    let html = fx.render_unit(v2, 0, &presenter_of(&["v2", "v5"]));
    let href = in_window(&mut fx, "w1", "app_b1", "");
    assert_eq!(inner_of(&html, "p", "b1"), format!("B one{}", back_link(&href, "↩")), "{html}");
}

#[test]
fn a_referrer_two_windows_hold_is_listed_once_per_window_in_window_order() {
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(v2, PTR_BACK_ROWS);
    fx.add_windows(&driving(&[("w1", "Zulu", "a.xml#app_b1"), ("w2", "Alpha", "a.xml#a1p")]));
    let html = fx.render_unit(v2, 0, &presenter_of(&["v2", "v5"]));
    let entries = [
        entry(&in_window(&mut fx, "w1", "app_b1", ""), "Fünfte: Zulu"),
        entry(&in_window(&mut fx, "w2", "app_b1", ""), "Fünfte: Alpha"),
    ];
    assert_eq!(back_popover_of(&html, "b1"), back_popover("B one", &entries), "{html}");
}

#[test]
fn referrers_in_two_windows_are_listed_one_each() {
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.set_rows(
        v2,
        r##"[{"selector":"tei-ref","entry":{"type":"pointer"},"link":{"type":"content"},"back_link":{"at":"end","text":"↩","label":"Back"}}]"##,
    );
    fx.add_windows(&driving(&[("w1", "Zulu", "a.xml#to_b"), ("w2", "Alpha", "a.xml#both_b")]));
    let html = fx.render_unit(v2, 0, &presenter_of(&["v2", "v5"]));
    let entries = [
        entry(&in_window(&mut fx, "w1", "to_b", ""), "Fünfte: Zulu"),
        entry(&in_window(&mut fx, "w2", "both_b", ""), "Fünfte: Alpha"),
    ];
    assert_eq!(back_popover_of(&html, "b1"), back_popover("B one", &entries), "{html}");
}

#[test]
fn a_popover_lists_a_chunked_views_units_in_unit_order_whatever_their_labels() {
    let mut fx = fixture(CONTENT_ROWS);
    let v2 = fx.views.v2;
    fx.db
        .with_lifecycle_tx(|tx| cross_links::label_units(tx.conn(), v2, &[Some("2"), Some("10")]))
        .expect("labels");
    let html = fx.render(&presenter_of(&["v1", "v2"]));
    let carried = "&amp;hide-slot=side";
    let entries = [
        entry(&fx.landing("/0002/v1", "b.xml", "b1", carried), "Erste: B eins"),
        entry(&fx.landing("/0002/v1", "b.xml", "b2", carried), "Erste"),
        entry(&fx.landing("/0002/v2", "b.xml", "b1", ""), "Zweite: 2"),
        entry(&fx.landing("/0002/v2", "b.xml", "b2", ""), "Zweite: 10"),
    ];
    assert_eq!(popover_of(&html, "both_b"), popover("both b", &entries), "{html}");
}

#[test]
fn a_driven_page_links_its_own_window_in_page_and_the_others_by_window() {
    let mut fx = fixture(CONTENT_ROWS);
    let v5 = fx.views.v5;
    fx.set_rows(v5, CONTENT_ROWS);
    fx.add_windows(&driving(&[("w1", "Zulu", "a.xml#a1p"), ("w2", "Alpha", "a.xml#a1p")]));
    define_toggle(&mut fx, &[v5]);
    let here = format!("#{}", fx.durable("a.xml", "a1p"));
    let carried = "&amp;datei-x=on";

    let first = fx.render_unit_state(v5, 0, "on", &presenter_of(&["v5"]));
    let other = in_window(&mut fx, "w2", "a1p", carried);
    assert_eq!(
        popover_of(&first, "here"),
        popover("here", &[entry(&here, "Zulu"), entry(&other, "Alpha")]),
        "{first}"
    );

    let second = fx.render_unit_state(v5, 1, "on", &presenter_of(&["v5"]));
    let other = in_window(&mut fx, "w1", "a1p", carried);
    assert_eq!(
        popover_of(&second, "here"),
        popover("here", &[entry(&other, "Zulu"), entry(&here, "Alpha")]),
        "{second}"
    );
}

#[test]
fn a_reference_from_a_file_based_view_has_one_destination_per_window() {
    let mut fx = fixture(CONTENT_ROWS);
    fx.add_windows(&driving(&[("w1", "Zulu", "a.xml#a2p"), ("w2", "Alpha", "a.xml#a2p")]));
    let html = fx.render(&presenter_of(&["v1", "v5"]));
    let entries = [
        entry(&fx.landing("/0002/v1", "a.xml", "a2p", "&amp;hide-slot=side"), "Erste: A zwei"),
        entry(&in_window(&mut fx, "w1", "a2p", ""), "Fünfte: Zulu"),
        entry(&in_window(&mut fx, "w2", "a2p", ""), "Fünfte: Alpha"),
    ];
    assert_eq!(popover_of(&html, "next"), popover("next", &entries), "{html}");
}

#[test]
fn windows_sharing_a_label_are_told_apart_by_their_position() {
    let mut fx = fixture(CONTENT_ROWS);
    fx.add_windows(&driving(&[("w1", "Zulu", "a.xml#a2p"), ("w2", "Zulu", "a.xml#a2p")]));
    let html = fx.render(&presenter_of(&["v5"]));
    let entries = [
        entry(&in_window(&mut fx, "w1", "a2p", ""), "Fünfte: Zulu (1)"),
        entry(&in_window(&mut fx, "w2", "a2p", ""), "Fünfte: Zulu (2)"),
    ];
    assert_eq!(popover_of(&html, "next"), popover("next", &entries), "{html}");
}

#[test]
fn a_window_with_a_blank_label_is_labelled_by_its_id() {
    let mut fx = fixture(CONTENT_ROWS);
    fx.add_windows(&driving(&[("w1", " ", "a.xml#a2p"), ("w2", "Zulu", "a.xml#a2p")]));
    let html = fx.render(&presenter_of(&["v5"]));
    let entries = [
        entry(&in_window(&mut fx, "w1", "a2p", ""), "Fünfte: w1"),
        entry(&in_window(&mut fx, "w2", "a2p", ""), "Fünfte: Zulu"),
    ];
    assert_eq!(popover_of(&html, "next"), popover("next", &entries), "{html}");
}

#[tokio::test]
async fn a_served_window_paints_a_name_inside_a_cells_node_with_its_id() {
    let mut fx = fixture(CONTENT_ROWS);
    fx.add_window();
    let id = fx
        .db
        .with_lifecycle_tx(|tx| Ok(cross_links::durable_id(tx.conn(), "a.xml", "here")))
        .expect("durable id");
    let (router, _dir) = serve(fx).await;
    let page = get(&router, "/0002/v5?w=w1").await;
    assert!(page.contains(&format!(r#" id="{id}""#)), "{page}");
}

#[tokio::test]
async fn a_window_destination_carries_no_at_or_w_of_the_request() {
    let mut fx = fixture(CONTENT_ROWS);
    let v5 = fx.views.v5;
    fx.set_rows(v5, CONTENT_ROWS);
    fx.add_windows(&driving(&[("w1", "Zulu", "a.xml#a1p"), ("w2", "Alpha", "a.xml#a1p")]));
    let a1p = fx.durable("a.xml", "a1p");
    let (router, _dir) = serve(fx).await;
    let page = get(&router, &format!("/0002/v5?w=w1&at={a1p}")).await;
    let hrefs = edition_hrefs(&page);
    assert!(hrefs.contains(&format!("/0002/v5?w=w2#{a1p}")), "{hrefs:?}");
}
