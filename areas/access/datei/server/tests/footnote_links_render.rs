//! A view's `links.references` link a reference to its entry: a footnote
//! slot's cell holds the entry, the references of the other text slots get
//! its number, their content or their sign as a link.

#![allow(clippy::disallowed_methods)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use datei_store_build::config::{InjectAt, LabelGenerator, LabelPart, Toggle, ToggleOption};
use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::page_setup::{self, InsertPosition};
use datei_store_build::ir::types::{SlotKind, SlotPickerAttribute, SlotPickerAttributeOp, UnreachedEntries};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::view_spec::ValueVariant;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{IrDb, IrError, NodeId, SourceFileId, ViewId};
use datei_store_build::odd::conflict::ConflictMap;
use datei_store_build::processing::dom_generator_ir::{MarkMap, MarkSegment};
use datei_store_build::processing::selector_match::parse as parse_selector;
use datei_web::viewer::entity_links::EntityLinks;
use datei_web::viewer::{HighlightSpec, RequestParams};
use rusqlite::Connection;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::support;
use crate::support::render::RenderExt;

const NUMBER_START: &str = r##"{"type":"number","at":"start"}"##;
const NUMBER_END: &str = r##"{"type":"number","at":"end"}"##;
const CONTENT: &str = r##"{"type":"content"}"##;
const POINTER: &str = r##"{"type":"pointer"}"##;
const VARIANT_RULE: &str = r##"{"type":"id_rule","pattern":"^ref\\.to\\.(.+)$","replacement":"$1"}"##;

/// One reference row of a `links.references` list.
fn row(selector: &str, entry: &str, link: &str) -> String {
    format!(r##"{{"selector":"{selector}","entry":{entry},"link":{link}}}"##)
}

fn rows(rows: &[String]) -> String {
    format!("[{}]", rows.join(","))
}

/// A one-file TEI: `body` and `back` inside `<text>`.
fn tei(body: &str, back: &str) -> String {
    format!(
        r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader/><text><body>{body}</body><back>{back}</back></text></TEI>"##
    )
}

const NOTES: &str = r##"<note xml:id="n1">First</note><note xml:id="n2">Second</note><note xml:id="n3">Third</note>"##;

/// A slot of a fixture's page setup.
#[derive(Clone)]
struct Slot {
    name: &'static str,
    picker: &'static str,
    /// The `type` attribute the picker requires.
    of_type: Option<&'static str>,
    footnote: bool,
    chunk_bound: bool,
    hideable: bool,
    unreached: UnreachedEntries,
}

/// A text slot over the `<div type=…>` named.
fn div(name: &'static str, of_type: &'static str) -> Slot {
    Slot {
        name,
        picker: "div",
        of_type: Some(of_type),
        footnote: false,
        chunk_bound: true,
        hideable: false,
        unreached: UnreachedEntries::Show,
    }
}

/// The slot over the whole `<body>`.
fn body(name: &'static str) -> Slot {
    Slot {
        name,
        picker: "body",
        of_type: None,
        footnote: false,
        chunk_bound: true,
        hideable: false,
        unreached: UnreachedEntries::Show,
    }
}

/// The footnote slot over `<back>`: it holds the targets of the chunk's
/// pointers and the sources linking to the chunk.
fn footnotes(name: &'static str) -> Slot {
    Slot {
        name,
        picker: "back",
        of_type: None,
        footnote: true,
        chunk_bound: false,
        hideable: false,
        unreached: UnreachedEntries::Show,
    }
}

impl Slot {
    fn hideable(mut self) -> Self {
        self.hideable = true;
        self
    }

    fn hiding_unreached(mut self) -> Self {
        self.unreached = UnreachedEntries::Hide;
        self
    }

    fn chunk_bound(mut self) -> Self {
        self.chunk_bound = true;
        self
    }
}

struct Fx {
    dir: TempDir,
    db: IrDb,
    view: ViewId,
    path: std::path::PathBuf,
}

/// The names of every view of the fixture's project.
fn view_names(fx: &Fx) -> HashSet<String> {
    let conn = Connection::open(&fx.path).expect("open");
    let mut stmt = conn.prepare("SELECT name FROM views").expect("prepare");
    stmt.query_map([], |r| r.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("names")
}

/// Files bound to one view in the order given, split at `<pb/>`; the grid
/// holds the slot names of `layout`, one inner list per row.
fn fixture_of(files: &[(&str, &str)], layout: &[&[&str]], slots: &[Slot]) -> Fx {
    let dir = TempDir::new().expect("tempdir");
    fixture_in(dir, "0002", files, layout, slots)
}

/// [`fixture_of`] with the project folder `project` under `dir`.
fn fixture_in(dir: TempDir, project: &str, files: &[(&str, &str)], layout: &[&[&str]], slots: &[Slot]) -> Fx {
    let project_dir = dir.path().join(project);
    std::fs::create_dir_all(&project_dir).expect("mkdir");
    let mut db = IrDb::open(&project_dir.with_extension("sqlite")).expect("open");
    let view = db.ensure_view("Edition").expect("view");
    let mut ids: Vec<SourceFileId> = Vec::new();
    for (i, (path, xml)) in files.iter().enumerate() {
        let sf = db
            .register_source_file(
                &datei_store_build::files::LogicalPath::new(path).unwrap(),
                path,
                ViewFileKind::Tei,
            )
            .expect("register");
        db.load_source_file(sf, xml, &ConflictMap::default()).expect("load");
        db.bind_view_file(view, sf, ViewFileKind::Tei, i as i32).expect("bind");
        ids.push(sf);
    }
    db.with_lifecycle_tx(|tx| {
        for sf in &ids {
            for (key, value) in [
                (ViewConfigKey::SplitConfigMode { source_file_id: *sf }, "per_element"),
                (ViewConfigKey::SplitConfigSplitElement { source_file_id: *sf }, "pb"),
            ] {
                view_config::set::<String>(tx, view, &key, &value.to_string())?;
            }
        }
        view_config::set::<bool>(tx, view, &ViewConfigKey::GranularityPreambleAsSeparateChunk, &true)
    })
    .expect("split");
    db.rebuild_after_pointer_config_change().expect("resolve");
    db.rebuild_route_map(view).expect("route map");
    db.materialise_layer_b_identity(view).expect("layer b");
    db.with_lifecycle_tx(|tx| {
        let conn = tx.conn();
        page_setup::seed_default(conn, view)?;
        for (r, names) in layout.iter().enumerate() {
            if r > 0 {
                page_setup::add_row_below(conn, view, r as u32 - 1)?;
            }
            for _ in 1..names.len() {
                page_setup::insert_item_in_row(conn, view, r as u32, InsertPosition::Right)?;
            }
        }
        let items = page_setup::list_grid_items(conn, view)?;
        let mut created: HashMap<&str, _> = HashMap::new();
        for (item, name) in items.iter().zip(layout.iter().flat_map(|r| r.iter())) {
            let slot = match created.get(name) {
                Some(slot) => *slot,
                None => {
                    let def = slots.iter().find(|s| s.name == *name).expect("slot def");
                    let attrs = def.of_type.map(|t| {
                        serde_json::to_string(&vec![SlotPickerAttribute {
                            attr: "type".into(),
                            op: SlotPickerAttributeOp::Eq,
                            value: Some(t.into()),
                        }])
                        .unwrap()
                    });
                    let slot = page_setup::create_slot(
                        conn,
                        view,
                        def.name,
                        SlotKind::Text,
                        page_setup::SlotFlags {
                            ignore_chunk_boundaries: !def.chunk_bound && def.footnote,
                            dom_equivalent: !def.footnote,
                            keep_only_targets_of_chunk_refs: def.footnote,
                            keep_only_sources_linking_to_chunk: def.footnote,
                            unreached_entries: def.unreached,
                        },
                        def.picker,
                        attrs.as_deref(),
                    )?;
                    created.insert(name, slot);
                    slot
                }
            };
            page_setup::bind_item_to_slot(conn, item.id, Some(slot))?;
            let def = slots.iter().find(|s| s.name == *name).expect("slot def");
            if def.hideable {
                page_setup::set_item_hideable(conn, view, item.id, true, name)?;
            }
        }
        Ok::<(), IrError>(())
    })
    .expect("page setup");
    Fx { dir, db, view, path: project_dir.with_extension("sqlite") }
}

fn fixture(xml: &str, layout: &[&[&str]], slots: &[Slot]) -> Fx {
    fixture_of(&[("d.xml", xml)], layout, slots)
}

/// The usual page: the `<body>` in row 0, the footnotes in row 1.
fn page(xml: &str) -> Fx {
    fixture(xml, &[&["text"], &["fn"]], &[body("text"), footnotes("fn")])
}

impl Fx {
    fn set(&mut self, key: ViewConfigKey, value: &str) {
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| view_config::set::<String>(tx, view, &key, &value.to_string()))
            .expect("config");
    }

    fn refs(&mut self, json: &str) {
        self.set(ViewConfigKey::LinksReferences, json);
    }

    fn render(&self, chunk: usize) -> String {
        self.db.render_html_for_chunk(self.view, chunk).expect("render")
    }

    fn render_with(
        &self,
        chunk: usize,
        variants: &[ValueVariant],
        params: &RequestParams,
        marks: Option<&MarkMap>,
        links: &EntityLinks,
    ) -> String {
        self.db
            .render_html_for_chunk_with_links(
                self.view,
                chunk,
                variants,
                &HighlightSpec::default(),
                params,
                marks,
                links,
            )
            .expect("render")
    }

    /// The durable id of the node with `xml_id`.
    fn durable(&self, xml_id: &str) -> String {
        Connection::open(&self.path)
            .expect("open")
            .query_row("SELECT durable_id FROM nodes WHERE xml_id = ?1", [xml_id], |r| r.get(0))
            .expect("durable id")
    }

    /// The id of the text node whose text is `text`.
    fn text_node(&self, text: &str) -> NodeId {
        NodeId(
            Connection::open(&self.path)
                .expect("open")
                .query_row("SELECT id FROM nodes WHERE kind = 'text' AND text_value = ?1", [text], |r| {
                    r.get(0)
                })
                .expect("text node"),
        )
    }

    /// Unit `chunk` as the presenter renders it, every view published.
    fn render_on_presenter(&self, chunk: usize) -> String {
        self.render_with(
            chunk,
            &[],
            &RequestParams::default(),
            None,
            &EntityLinks::presenter("/0002", view_names(self)),
        )
    }

    /// The presenter's address of the unit holding the element with
    /// `xml_id`, landing on it.
    fn landing(&self, xml_id: &str) -> String {
        let slug = support::slug(&Connection::open(&self.path).expect("open"), self.view);
        let id = encoded(&self.durable(xml_id));
        format!("/0002/{}?at={id}#{id}", urlencoding::encode(&slug))
    }

    /// The footnote number link to the entry with `xml_id`.
    fn number(&self, xml_id: &str, n: usize) -> String {
        number_link(&self.durable(xml_id), n)
    }
}

fn encoded(durable: &str) -> String {
    urlencoding::encode(durable).into_owned()
}

fn number_link(durable: &str, n: usize) -> String {
    format!(
        r##"<a class="datei-link-number" role="doc-noteref" href="#{}">{n}</a>"##,
        encoded(durable)
    )
}

/// The element with `xml_id`, whole: its start tag to its end tag. The
/// elements asked for do not nest their own name.
fn element<'a>(html: &'a str, xml_id: &str) -> &'a str {
    let at = html
        .find(&format!(r##"data-xml-id="{xml_id}""##))
        .unwrap_or_else(|| panic!("{xml_id} not rendered: {html}"));
    let start = html[..at].rfind("<tei-").expect("start tag");
    let name_end = html[start + 1..].find([' ', '>']).expect("name") + start + 1;
    let close = format!("</{}>", &html[start + 1..name_end]);
    let end = html[at..].find(&close).expect("end tag") + at + close.len();
    &html[start..end]
}

/// What `element` holds between its start tag and its end tag.
fn inner<'a>(html: &'a str, xml_id: &str) -> &'a str {
    let el = element(html, xml_id);
    let open_end = el.find('>').expect("start tag end") + 1;
    let close_start = el.rfind("</").expect("end tag");
    &el[open_end..close_start]
}

/// A reference link of either form, `datei-link-number` or `datei-link-content`, in page order.
fn footnote_anchors(html: &str) -> Vec<&str> {
    let mut anchors: Vec<(usize, &str)> = ["<a class=\"datei-link-number\"", "<a class=\"datei-link-content\""]
        .iter()
        .flat_map(|open| html.match_indices(open))
        .map(|(i, _)| (i, &html[i..i + html[i..].find("\">").expect("anchor end") + 2]))
        .collect();
    anchors.sort_unstable_by_key(|&(i, _)| i);
    anchors.into_iter().map(|(_, a)| a).collect()
}

const BASE: &str = r##"<p>one <ptr xml:id="r1" target="#n1"/> two <ptr xml:id="r2" target="#n2"/></p>"##;

fn pointers(link: &str) -> String {
    rows(&[row("tei-ptr", POINTER, link)])
}

#[test]
fn a_pointer_to_a_held_note_renders_its_number_as_a_link() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    assert_eq!(inner(&html, "r1"), fx.number("n1", 1), "{html}");
    assert_eq!(inner(&html, "r2"), fx.number("n2", 2), "{html}");
}

#[test]
fn every_footnote_link_points_at_exactly_one_element_id_on_the_page() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    let anchors = footnote_anchors(&html);
    assert_eq!(anchors.len(), 2, "{html}");
    for anchor in anchors {
        let href = anchor
            .split("href=\"#")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("href");
        let id = urlencoding::decode(href).expect("decode").into_owned();
        assert_eq!(html.matches(&format!(r##" id="{id}""##)).count(), 1, "{id}: {html}");
    }
}

#[test]
fn pointers_and_a_variant_anchor_are_numbered_in_text_order_across_rows() {
    let xml = tei(
        r##"<div type="a"><p>a <ptr xml:id="r1" target="#n1"/> b <anchor xml:id="ref.to.var.x" type="variant"/></p></div>
<div type="b"><p>c <ptr xml:id="r2" target="#n2"/></p></div>"##,
        r##"<note xml:id="n1">First</note><note xml:id="n2">Second</note><app xml:id="var.x" target="#ref.to.var.x">Variant</app>"##,
    );
    let mut fx = fixture(
        &xml,
        &[&["a"], &["b"], &["fn"]],
        &[div("a", "a"), div("b", "b"), footnotes("fn")],
    );
    fx.refs(&rows(&[
        row("tei-ptr", POINTER, NUMBER_START),
        row(r##"tei-anchor[data-type=\"variant\"]"##, VARIANT_RULE, NUMBER_START),
    ]));
    let html = fx.render(0);
    assert_eq!(inner(&html, "r1"), fx.number("n1", 1), "{html}");
    assert_eq!(inner(&html, "ref.to.var.x"), fx.number("var.x", 2), "{html}");
    assert_eq!(inner(&html, "r2"), fx.number("n2", 3), "{html}");
}

const SPELLING: &str = r##"{"name":"spelling","places":[{"element":"w","attribute":"norm"}]}"##;
const SUBSTITUTE_NORM: &str = r##"{"spelling":{"level":"norm","substitute":true}}"##;

#[test]
fn a_reference_inside_a_substituted_word_keeps_its_footnote_number() {
    let xml = tei(
        r##"<p><w xml:id="w1" norm="Normal">Ori<ptr xml:id="r1" target="#n1"/>ginal</w> <ptr xml:id="r2" target="#n2"/></p>"##,
        NOTES,
    );
    let mut fx = page(&xml);
    fx.refs(&pointers(NUMBER_START));
    let realisations = support::realisations(&[SPELLING]);
    fx.db
        .with_lifecycle_tx(|tx| IrDb::set_realisations_in_conn(tx.conn(), &realisations))
        .expect("declare");
    fx.set(ViewConfigKey::ViewRealisation, SUBSTITUTE_NORM);
    let html = fx.render(0);
    assert!(html.contains(">Normal<"), "{html}");
    assert!(!html.contains(">Ori"), "{html}");
    assert_eq!(inner(&html, "r1"), fx.number("n1", 1), "{html}");
    assert_eq!(inner(&html, "r2"), fx.number("n2", 2), "{html}");
}

#[test]
fn a_number_sits_at_the_start_or_the_end_of_the_element() {
    let xml = tei(r##"<p><ref xml:id="rf" target="#n1">word</ref></p>"##, NOTES);
    let mut fx = page(&xml);
    let rule = |at: &str| rows(&[row("tei-ref", POINTER, at)]);
    fx.refs(&rule(NUMBER_START));
    let html = fx.render(0);
    assert_eq!(inner(&html, "rf"), format!("{}word", fx.number("n1", 1)), "{html}");
    fx.refs(&rule(NUMBER_END));
    let html = fx.render(0);
    assert_eq!(inner(&html, "rf"), format!("word{}", fx.number("n1", 1)), "{html}");
}

fn label(text: &str, at: InjectAt) -> ValueVariant {
    ValueVariant {
        selector: parse_selector("tei-ref").unwrap(),
        label_generator: LabelGenerator {
            parts: vec![LabelPart::Text { value: text.to_string() }],
            inject_at: at,
        },
        order_idx: 0,
    }
}

const INJECTED: &str = r##"<datei-label class="datei-label">L</datei-label>"##;

#[test]
fn a_start_number_precedes_a_start_label_and_an_end_number_follows_an_end_label() {
    let xml = tei(r##"<p><ref xml:id="rf" target="#n1">word</ref></p>"##, NOTES);
    let mut fx = page(&xml);
    for (at, inject, expected) in [
        (NUMBER_START, InjectAt::Start, "{N}{L}word"),
        (NUMBER_END, InjectAt::End, "word{L}{N}"),
    ] {
        fx.refs(&rows(&[row("tei-ref", POINTER, at)]));
        let html = fx.render_with(
            0,
            &[label("L", inject)],
            &RequestParams::default(),
            None,
            &EntityLinks::default(),
        );
        let expected = expected.replace("{N}", &fx.number("n1", 1)).replace("{L}", INJECTED);
        assert_eq!(inner(&html, "rf"), expected, "{html}");
    }
}

#[test]
fn a_content_row_wraps_the_content_of_the_element_in_a_link() {
    let xml = tei(r##"<p><ref xml:id="rf" target="#n1">word</ref></p>"##, NOTES);
    let mut fx = page(&xml);
    fx.refs(&rows(&[row("tei-ref", POINTER, CONTENT)]));
    let html = fx.render(0);
    assert_eq!(
        inner(&html, "rf"),
        format!(
            r##"<a class="datei-link-content" href="#{}">word</a>"##,
            encoded(&fx.durable("n1"))
        ),
        "{html}"
    );
}

/// The same page with no `links.references`.
fn unlinked(xml: &str) -> String {
    page(xml).render(0)
}

#[test]
fn a_number_row_to_a_target_no_footnote_slot_holds_links_its_content() {
    // `p2` is a pointer target the footnote slot does not reach.
    let xml = tei(r##"<p xml:id="p2">x</p><p><ptr xml:id="r1" target="#p2"/></p>"##, NOTES);
    let mut fx = page(&xml);
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    assert_eq!(
        inner(&html, "r1"),
        format!(r##"<a class="datei-link-content" href="#{}"></a>"##, encoded(&fx.durable("p2"))),
        "{html}"
    );
}

#[test]
fn an_unresolved_pointer_renders_as_without_the_rows() {
    let xml = tei(r##"<p><ptr xml:id="r1" target="#nowhere"/></p>"##, NOTES);
    let mut fx = page(&xml);
    let plain = fx.render(0);
    fx.refs(&pointers(NUMBER_START));
    assert_eq!(fx.render(0), plain);
}

#[test]
fn a_pointer_to_two_held_entries_opens_a_popover_numbering_its_entries_not_the_notes() {
    let xml = tei(r##"<p><ptr xml:id="r1" target="#n1 #n2"/></p>"##, NOTES);
    let mut fx = page(&xml);
    let plain = fx.render(0);
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    for note in ["n1", "n2"] {
        assert_eq!(element(&html, note), element(&plain, note), "{html}");
    }
    // Both entries are in the page's unit, so each reads its label and its
    // ordinal among the two.
    let entry = |id, k| format!(r##"<a href="#{}">Chunk 1 {k}</a>"##, encoded(&fx.durable(id)));
    assert_eq!(
        inner(&html, "r1"),
        format!(
            r#"<button type="button" class="datei-link-trigger" popovertarget="datei-link-popover-1"></button><span popover class="datei-link-popover" id="datei-link-popover-1">{}{}</span>"#,
            entry("n1", 1),
            entry("n2", 2)
        )
    );
}

#[test]
fn an_id_rule_that_does_not_match_renders_as_without_the_rows() {
    let xml = tei(
        r##"<p><anchor xml:id="other.x" type="variant"/></p>"##,
        r##"<app xml:id="var.x" target="#other.x">Variant</app>"##,
    );
    let mut fx = page(&xml);
    let plain = fx.render(0);
    // The page holds the app: only the rule fails.
    assert!(plain.contains(r##"data-xml-id="var.x""##), "{plain}");
    fx.refs(&rows(&[row(
        r##"tei-anchor[data-type=\"variant\"]"##,
        VARIANT_RULE,
        NUMBER_START,
    )]));
    assert_eq!(fx.render(0), plain);
}

#[test]
fn an_id_rule_whose_entry_is_in_another_file_renders_as_without_the_rules() {
    let text = tei(r##"<p><anchor xml:id="ref.to.var.y" type="variant"/></p>"##, NOTES);
    let other = tei("<p>other</p>", r##"<app xml:id="var.y" target="#ref.to.var.y">Variant</app>"##);
    let files = [("d.xml", text.as_str()), ("e.xml", other.as_str())];
    let slots = [body("text"), footnotes("fn")];
    let layout: &[&[&str]] = &[&["text"], &["fn"]];
    let mut fx = fixture_of(&files, layout, &slots);
    let plain = fx.render(0);
    fx.refs(&rows(&[row(
        r##"tei-anchor[data-type=\"variant\"]"##,
        VARIANT_RULE,
        NUMBER_START,
    )]));
    assert_eq!(fx.render(0), plain);
}

#[test]
fn two_references_to_one_entry_show_the_same_number() {
    let xml = tei(
        r##"<p><ptr xml:id="r1" target="#n1"/><ptr xml:id="r2" target="#n2"/><ptr xml:id="r3" target="#n1"/></p>"##,
        NOTES,
    );
    let mut fx = page(&xml);
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    assert_eq!(inner(&html, "r1"), fx.number("n1", 1), "{html}");
    assert_eq!(inner(&html, "r2"), fx.number("n2", 2), "{html}");
    assert_eq!(inner(&html, "r3"), fx.number("n1", 1), "{html}");
}

#[test]
fn a_text_slot_bound_to_two_grid_items_numbers_each_reference_alike() {
    let mut fx = fixture(
        &tei(BASE, NOTES),
        &[&["text", "text"], &["fn"]],
        &[body("text"), footnotes("fn")],
    );
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    for (id, n, entry) in [("r1", 1, "n1"), ("r2", 2, "n2")] {
        let link = fx.number(entry, n);
        // The id is emitted once per page; the element is told apart by
        // its element name and attributes, so count the links instead.
        assert_eq!(html.matches(&link).count(), 2, "{id}: {html}");
    }
}

#[test]
fn a_hidden_footnote_slot_keeps_the_numbers_and_the_links() {
    let xml = tei(BASE, NOTES);
    let layout: &[&[&str]] = &[&["text"], &["fn"]];
    let slots = [body("text"), footnotes("fn").hideable()];
    let mut fx = fixture(&xml, layout, &slots);
    fx.refs(&pointers(NUMBER_START));
    let shown = fx.render(0);
    let hidden = fx.render_with(
        0,
        &[],
        &RequestParams::from_query_map(&HashMap::from([("hide-slot".into(), "fn".into())])),
        None,
        &EntityLinks::default(),
    );
    assert_ne!(shown, hidden);
    assert_eq!(inner(&hidden, "r1"), fx.number("n1", 1), "{hidden}");
    assert_eq!(inner(&hidden, "r2"), fx.number("n2", 2), "{hidden}");
    assert_eq!(inner(&hidden, "r1"), inner(&shown, "r1"));
}

#[test]
fn a_hidden_text_slot_leaves_the_visible_numbers_those_of_the_full_sequence() {
    let xml = tei(
        r##"<div type="a"><p><ptr xml:id="r1" target="#n1"/></p></div>
<div type="b"><p><ptr xml:id="r2" target="#n2"/></p></div>"##,
        NOTES,
    );
    let layout: &[&[&str]] = &[&["a"], &["b"], &["fn"]];
    let slots = [div("a", "a").hideable(), div("b", "b"), footnotes("fn")];
    let mut fx = fixture(&xml, layout, &slots);
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render_with(
        0,
        &[],
        &RequestParams::from_query_map(&HashMap::from([("hide-slot".into(), "a".into())])),
        None,
        &EntityLinks::default(),
    );
    assert_eq!(inner(&html, "r2"), fx.number("n2", 2), "{html}");
}

#[test]
fn numbers_follow_grid_order_then_text_order_and_restart_in_the_next_unit() {
    // Grid order is b, a; the second unit holds `c`.
    let xml = tei(
        r##"<div type="a"><p><ptr xml:id="ra1" target="#n1"/><ptr xml:id="ra2" target="#n2"/></p></div>
<div type="b"><p><ptr xml:id="rb" target="#n3"/></p></div>
<pb n="2"/>
<div type="c"><p><ptr xml:id="rc" target="#n4"/></p></div>"##,
        r##"<note xml:id="n1">1</note><note xml:id="n2">2</note><note xml:id="n3">3</note><note xml:id="n4">4</note>"##,
    );
    let layout: &[&[&str]] = &[&["b"], &["a"], &["c"], &["fn"]];
    let slots = [div("a", "a"), div("b", "b"), div("c", "c"), footnotes("fn")];
    let mut fx = fixture(&xml, layout, &slots);
    fx.refs(&pointers(NUMBER_START));
    let first = fx.render(0);
    assert_eq!(inner(&first, "rb"), fx.number("n3", 1), "{first}");
    assert_eq!(inner(&first, "ra1"), fx.number("n1", 2), "{first}");
    assert_eq!(inner(&first, "ra2"), fx.number("n2", 3), "{first}");
    let next = fx.render(1);
    assert_eq!(inner(&next, "rc"), fx.number("n4", 1), "{next}");
}

#[test]
fn a_number_row_to_an_entry_in_the_next_unit_links_its_content_there() {
    let xml = tei(
        r##"<p><ptr xml:id="r1" target="#n1"/></p><pb n="2"/><p><ptr xml:id="r2" target="#n2"/></p>"##,
        NOTES,
    );
    // A footnote slot bound to the unit: `<back>` lies in the second.
    let layout: &[&[&str]] = &[&["text"], &["fn"]];
    let slots = [body("text"), footnotes("fn").chunk_bound()];
    let mut fx = fixture(&xml, layout, &slots);
    fx.refs(&pointers(NUMBER_START));
    let first = fx.render_on_presenter(0);
    assert_eq!(
        inner(&first, "r1"),
        format!(r##"<a class="datei-link-content" href="{}"></a>"##, fx.landing("n1")),
        "{first}"
    );
    let second = fx.render_on_presenter(1);
    assert_eq!(inner(&second, "r2"), fx.number("n2", 1), "{second}");
}

#[test]
fn a_target_in_a_hidden_text_slot_links_to_its_unit_not_the_page() {
    let xml = tei(
        r##"<div type="a"><p xml:id="pa">x</p></div>
<div type="b"><p><ref xml:id="r" target="#pa">to a</ref></p></div>"##,
        NOTES,
    );
    let layout: &[&[&str]] = &[&["a"], &["b"], &["fn"]];
    let slots = [div("a", "a").hideable(), div("b", "b"), footnotes("fn")];
    let mut fx = fixture(&xml, layout, &slots);
    fx.refs(&rows(&[row("tei-ref", POINTER, CONTENT)]));
    let html = fx.render_with(
        0,
        &[],
        &RequestParams::from_query_map(&HashMap::from([("hide-slot".into(), "a".into())])),
        None,
        &EntityLinks::presenter("/0002", view_names(&fx)),
    );
    let landing = fx.landing("pa");
    let (address, id) = landing.split_once('#').expect("fragment");
    assert_eq!(
        inner(&html, "r"),
        format!(r##"<a class="datei-link-content" href="{address}&amp;hide-slot=a#{id}">to a</a>"##),
        "{html}"
    );
}

#[test]
fn an_id_rule_entry_in_the_next_unit_links_there_like_a_pointer() {
    let xml = tei(
        r##"<p><anchor xml:id="ref.to.var.x" type="variant"/></p><pb n="2"/><p><app xml:id="var.x">Variant</app></p>"##,
        NOTES,
    );
    let mut fx = page(&xml);
    fx.refs(&rows(&[row(
        r##"tei-anchor[data-type=\"variant\"]"##,
        VARIANT_RULE,
        NUMBER_START,
    )]));
    let html = fx.render_on_presenter(0);
    assert_eq!(
        inner(&html, "ref.to.var.x"),
        format!(r##"<a class="datei-link-content" href="{}"></a>"##, fx.landing("var.x")),
        "{html}"
    );
}

#[test]
fn an_element_in_both_lists_renders_only_the_reference_link() {
    let xml = tei(r##"<p><ref xml:id="rf" target="#n1">word</ref></p>"##, NOTES);
    let mut fx = page(&xml);
    fx.set(ViewConfigKey::LinksEntities, r##"["ref"]"##);
    fx.refs(&rows(&[row("tei-ref", POINTER, CONTENT)]));
    let html = fx.render_with(
        0,
        &[],
        &RequestParams::default(),
        None,
        &EntityLinks::presenter("/0002", view_names(&fx)),
    );
    assert_eq!(
        inner(&html, "rf"),
        format!(
            r##"<a class="datei-link-content" href="#{}">word</a>"##,
            encoded(&fx.durable("n1"))
        ),
        "{html}"
    );
}

#[test]
fn a_number_inside_a_register_link_is_plain_text() {
    let xml = tei(
        r##"<p><persName xml:id="pn" ref="#FOLLEN"><ptr xml:id="r1" target="#n1"/>Follen</persName></p>"##,
        NOTES,
    );
    let mut fx = page(&xml);
    fx.set(ViewConfigKey::LinksEntities, r##"["persName"]"##);
    fx.refs(&pointers(NUMBER_START));
    let persons = tei(
        "",
        r##"<listPerson><person xml:id="FOLLEN"><persName>Follen</persName></person></listPerson>"##,
    );
    // The register file makes `#FOLLEN` resolve to one entity.
    let persons_file = fx
        .db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("reg/persons.xml").unwrap(),
            "reg/persons.xml",
            ViewFileKind::Tei,
        )
        .expect("register");
    fx.db
        .load_source_file(persons_file, &persons, &ConflictMap::default())
        .expect("load");
    let persons_view = fx.db.ensure_view("Personen").expect("view");
    fx.db
        .bind_view_file(persons_view, persons_file, ViewFileKind::Tei, 0)
        .expect("bind");
    let slug = fx
        .db
        .with_lifecycle_tx(|tx| {
            support::seed_default_with_main_text_slot(tx.conn(), persons_view)?;
            Ok::<_, IrError>(support::slug(tx.conn(), persons_view))
        })
        .expect("persons view");
    fx.db
        .with_lifecycle_tx(|tx| {
            datei_store_build::ir::registers::write(
                tx.conn(),
                &[datei_store_build::ir::registers::Register {
                    file: "reg/persons.xml".into(),
                    view: slug,
                    copies: Vec::new(),
                }],
            )
        })
        .expect("registers");
    fx.db.rebuild_after_pointer_config_change().expect("resolve");
    fx.db.rebuild_route_map(persons_view).expect("route map");
    fx.db.materialise_layer_b_identity(persons_view).expect("layer b");
    let html = fx.render_with(
        0,
        &[],
        &RequestParams::default(),
        None,
        &EntityLinks::presenter("/0002", view_names(&fx)),
    );
    let at = html.find(r##"data-xml-id="pn""##).expect("persName");
    let tail = &html[at..];
    assert!(tail.contains("<a class=\"datei-link-entity\""), "{html}");
    assert_eq!(inner(&html, "r1"), "1", "number is text inside the register link: {html}");
}

const SIGN_START: &str = r##"{"type":"sign","at":"start","text":"*","label":"Note"}"##;

#[test]
fn a_sign_row_to_a_held_note_links_its_sign_unnumbered() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.refs(&pointers(SIGN_START));
    let html = fx.render(0);
    assert_eq!(
        inner(&html, "r1"),
        format!(
            r##"<a class="datei-link-sign" href="#{}" aria-label="Note">*</a>"##,
            encoded(&fx.durable("n1"))
        ),
        "{html}"
    );
}

#[test]
fn a_sign_inside_a_content_link_is_its_text() {
    let xml = tei(
        r##"<p><ref xml:id="rf" target="#n1">word <ptr xml:id="r1" target="#n2"/></ref></p>"##,
        NOTES,
    );
    let mut fx = page(&xml);
    fx.refs(&rows(&[row("tei-ref", POINTER, CONTENT), row("tei-ptr", POINTER, SIGN_START)]));
    let html = fx.render(0);
    assert_eq!(inner(&html, "r1"), "*", "{html}");
}

#[test]
fn overlapping_rows_apply_the_first_matching_row() {
    let xml = tei(r##"<p><ref xml:id="rf" target="#n1">word</ref></p>"##, NOTES);
    let mut fx = page(&xml);
    fx.refs(&rows(&[row("tei-ref", POINTER, NUMBER_END), row("tei-ref", POINTER, CONTENT)]));
    let html = fx.render(0);
    assert_eq!(inner(&html, "rf"), format!("word{}", fx.number("n1", 1)), "{html}");
}

#[test]
fn the_preview_and_the_presenter_render_the_same_text_cell() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.refs(&pointers(NUMBER_START));
    let params = RequestParams::default();
    let preview = fx.render_with(0, &[], &params, None, &EntityLinks::preview("0002"));
    let presenter = fx.render_with(0, &[], &params, None, &EntityLinks::presenter("/0002", view_names(&fx)));
    assert!(preview.contains("datei-link-number"), "{preview}");
    assert_eq!(preview, presenter);
}

#[test]
fn whitespace_rules_add_no_space_in_or_around_a_numbered_reference() {
    let xml = tei(r##"<p><w>a</w><ptr xml:id="r1" target="#n1"/><w>b</w></p>"##, NOTES);
    let mut fx = page(&xml);
    fx.set(ViewConfigKey::WhitespaceRules, r##"[{"after":"tei-w"}]"##);
    let plain = fx.render(0);
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    let number = fx.number("n1", 1);
    assert_eq!(inner(&html, "r1"), number, "{html}");
    // The space after `a` and the unspaced `<ptr>`..`<w>` seam are those of
    // the render without the rows.
    assert!(
        html.contains("</tei-w> <tei-ptr") && html.contains("</tei-ptr><tei-w"),
        "{html}"
    );
    let entry_number = "<datei-link-marker>1</datei-link-marker>";
    assert_eq!(html.replace(entry_number, "").replace(&number, ""), plain);
}

fn mark(start: usize, end: usize, id: &str) -> Vec<MarkSegment> {
    vec![MarkSegment {
        start,
        end,
        id: id.into(),
        approximate: false,
        requested: false,
    }]
}

#[test]
fn a_mark_inside_a_content_link_stays_inside_the_link_and_a_number_is_never_marked() {
    let xml = tei(
        r##"<p>lead <ptr xml:id="r1" target="#n1"/><ref xml:id="rf" target="#n2">word</ref></p>"##,
        NOTES,
    );
    let mut fx = page(&xml);
    fx.refs(&rows(&[
        row("tei-ptr", POINTER, NUMBER_START),
        row("tei-ref", POINTER, CONTENT),
    ]));
    let marks: MarkMap = HashMap::from([
        (fx.text_node("word"), mark(0, 4, "hit-1")),
        (fx.text_node("lead "), mark(0, 4, "hit-0")),
    ]);
    let html = fx.render_with(0, &[], &RequestParams::default(), Some(&marks), &EntityLinks::default());
    assert_eq!(
        inner(&html, "rf"),
        format!(
            r##"<a class="datei-link-content" href="#{}"><mark class="datei-search-hit" id="hit-1">word</mark></a>"##,
            encoded(&fx.durable("n2"))
        ),
        "{html}"
    );
    assert_eq!(inner(&html, "r1"), fx.number("n1", 1), "{html}");
}

#[tokio::test]
async fn a_page_loaded_at_an_entry_keeps_the_reference_links_pointing_at_its_id() {
    let dir = TempDir::new().expect("tempdir");
    let xml = tei(
        r##"<p><ptr xml:id="r1" target="#n1"/></p><pb n="2"/><p><ptr xml:id="r2" target="#n2"/></p>"##,
        NOTES,
    );
    let mut fx = fixture_in(
        dir,
        "0002",
        &[("d.xml", &xml)],
        &[&["text"], &["fn"]],
        &[body("text"), footnotes("fn")],
    );
    fx.refs(&pointers(NUMBER_START));
    let entry = fx.durable("n2");
    let slug = support::slug(&Connection::open(&fx.path).expect("open"), fx.view);
    let Fx { dir, mut db, .. } = fx;
    support::mark_all_published(&mut db, &support::shortcode("0002"));
    db.close().expect("close");
    let state = crate::support::state(
        dir.path(),
        HashMap::from([(support::shortcode("0002"), "Keller".into())]),
        Default::default(),
    )
    .await
    .expect("state");
    let uri = format!("/0002/{slug}?at={}", encoded(&entry));
    let resp = crate::support::mount(Arc::new(state))
        .oneshot(Request::get(&uri).body(Body::empty()).unwrap())
        .await
        .expect("oneshot");
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    let html = String::from_utf8_lossy(&bytes);
    assert!(html.contains(&format!(r##" id="{entry}""##)), "{html}");
    assert!(html.contains(&number_link(&entry, 1)), "{html}");
}

#[test]
fn an_id_rule_whose_derived_id_is_duplicated_in_the_file_links_to_its_first_occurrence() {
    let xml = tei(
        r##"<p><anchor xml:id="ref.to.var.x" type="variant"/></p>"##,
        r##"<app xml:id="var.x" target="#ref.to.var.x">One</app><app xml:id="var.x" target="#ref.to.var.x">Two</app>"##,
    );
    let mut fx = page(&xml);
    fx.refs(&rows(&[row(
        r##"tei-anchor[data-type=\"variant\"]"##,
        VARIANT_RULE,
        NUMBER_START,
    )]));
    let html = fx.render(0);
    assert_eq!(inner(&html, "ref.to.var.x"), fx.number("var.x", 1), "{html}");
}

#[test]
fn a_content_row_does_not_consume_a_number() {
    let xml = tei(
        r##"<p><ptr xml:id="r1" target="#n1"/><ref xml:id="r2" target="#n2"/></p>"##,
        NOTES,
    );
    let mut fx = page(&xml);
    fx.refs(&rows(&[
        row("tei-ptr", POINTER, CONTENT),
        row("tei-ref", POINTER, NUMBER_START),
    ]));
    let html = fx.render(0);
    assert_eq!(inner(&html, "r2"), fx.number("n2", 1), "{html}");
}

const ENTRY_NUMBER: &str = "datei-link-marker";

/// The start tags of the `names` elements in render order, each with the
/// entry number that directly follows it (`:n`), if any.
fn opens(html: &str, names: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in html.match_indices("<tei-") {
        let end = at + html[at..].find('>').expect("tag end") + 1;
        let name = html[at + 1..end - 1].split([' ', '/']).next().expect("name");
        if !names.contains(&name) {
            continue;
        }
        let marker = format!("<{ENTRY_NUMBER}>");
        let number = html[end..].strip_prefix(&marker).map(|rest| {
            let n = rest.split('<').next().expect("number");
            format!(":{n}")
        });
        let xml_id = html[at..end]
            .split("data-xml-id=\"")
            .nth(1)
            .and_then(|r| r.split('"').next())
            .unwrap_or("");
        out.push(format!("{name}[{xml_id}]{}", number.unwrap_or_default()));
    }
    out
}

/// The element opening right before the start tag of `xml_id`.
fn parent_open<'a>(html: &'a str, xml_id: &str) -> &'a str {
    let at = html.find(&format!(r##"data-xml-id="{xml_id}""##)).expect("rendered");
    let start = html[..at].rfind("<tei-").expect("start tag");
    let before = &html[..start];
    assert!(before.ends_with('>'), "{html}");
    &before[before.rfind("<tei-").expect("parent")..]
}

const SCRAMBLED: &str =
    r##"<p><ptr xml:id="r1" target="#n3"/><ptr xml:id="r2" target="#n1"/><ptr xml:id="r3" target="#n2"/></p>"##;

fn note_opens(html: &str) -> Vec<String> {
    opens(html, &["tei-note"])
}

#[test]
fn a_footnote_slot_lists_its_numbered_entries_in_number_order_each_marked() {
    let mut fx = page(&tei(SCRAMBLED, NOTES));
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    assert_eq!(
        note_opens(&html),
        ["tei-note[n3]:1", "tei-note[n1]:2", "tei-note[n2]:3"],
        "{html}"
    );
}

const GROUPED_BACK: &str = r##"<noteGrp xml:id="g"><note xml:id="n1">First</note><note xml:id="n2">Second</note></noteGrp><listApp xml:id="l"><app xml:id="a1">Variant</app></listApp>"##;

#[test]
fn entries_in_two_containers_form_one_number_ordered_list_each_in_its_container() {
    let xml = tei(
        r##"<p><ptr xml:id="r1" target="#n1"/><ptr xml:id="r2" target="#a1"/><ptr xml:id="r3" target="#n2"/></p>"##,
        GROUPED_BACK,
    );
    let mut fx = page(&xml);
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    assert_eq!(
        opens(&html, &["tei-notegrp", "tei-note", "tei-listapp", "tei-app"]),
        [
            "tei-notegrp[g]",
            "tei-note[n1]:1",
            "tei-listapp[l]",
            "tei-app[a1]:2",
            "tei-notegrp[g]",
            "tei-note[n2]:3",
        ],
        "{html}"
    );
    for (entry, container) in [("n1", "tei-notegrp"), ("a1", "tei-listapp"), ("n2", "tei-notegrp")] {
        let parent = parent_open(&html, entry);
        assert!(parent.starts_with(&format!("<{container} ")), "{entry}: {html}");
    }
}

const UNREACHED_NOTES: &str = r##"<note xml:id="n1">First</note><note xml:id="n2">Second</note><note xml:id="n3">Third</note><note xml:id="n4">Fourth</note>"##;

/// The notes `n2` and `n4` are held (the refs point at them) but no
/// reference row matches those refs, so they are unreached.
const TWO_REFS: &str = r##"<p><ptr xml:id="r1" target="#n3"/><ptr xml:id="r2" target="#n1"/><ref xml:id="r3" target="#n2"/><ref xml:id="r4" target="#n4"/></p>"##;

fn unreached_page(slot: Slot) -> Fx {
    let mut fx = fixture(&tei(TWO_REFS, UNREACHED_NOTES), &[&["text"], &["fn"]], &[body("text"), slot]);
    fx.refs(&pointers(NUMBER_START));
    fx
}

#[test]
fn unreached_entries_follow_the_numbered_ones_in_source_order_when_shown() {
    let html = unreached_page(footnotes("fn")).render(0);
    assert_eq!(
        note_opens(&html),
        ["tei-note[n3]:1", "tei-note[n1]:2", "tei-note[n2]", "tei-note[n4]"],
        "{html}"
    );
    // Each entry sits in its own reopened `back`.
    assert_eq!(html.matches("<tei-back").count(), 4, "{html}");
}

#[test]
fn a_slot_hiding_unreached_entries_renders_exactly_its_numbered_entries() {
    let html = unreached_page(footnotes("fn").hiding_unreached()).render(0);
    assert_eq!(note_opens(&html), ["tei-note[n3]:1", "tei-note[n1]:2"], "{html}");
}

#[test]
fn an_entry_in_two_slots_has_its_id_once_and_its_marker_in_both() {
    let mut fx = fixture(&tei(BASE, NOTES), &[&["text"], &["fn", "fn"]], &[body("text"), footnotes("fn")]);
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    let id = fx.durable("n1");
    assert_eq!(html.matches(&format!(r##" id="{id}""##)).count(), 1, "{html}");
    assert_eq!(
        note_opens(&html),
        ["tei-note[n1]:1", "tei-note[n2]:2", "tei-note[n1]:1", "tei-note[n2]:2"],
        "{html}"
    );
}

#[test]
fn whitespace_rules_space_after_each_entry_in_the_new_order() {
    let mut fx = page(&tei(SCRAMBLED, NOTES));
    fx.set(ViewConfigKey::WhitespaceRules, r##"[{"after":"tei-note"}]"##);
    fx.refs(&pointers(NUMBER_START));
    let html = fx.render(0);
    for id in ["n3", "n1", "n2"] {
        let spaced = format!("{} </tei-back>", element(&html, id));
        assert!(html.contains(&spaced), "{id}: {html}");
    }
    assert_eq!(note_opens(&html), ["tei-note[n3]:1", "tei-note[n1]:2", "tei-note[n2]:3"]);
}

#[test]
fn a_view_without_references_renders_its_footnote_slot_with_entries_as_before() {
    let xml = tei(SCRAMBLED, NOTES);
    let mut fx = page(&xml);
    let plain = fx.render(0);
    assert_eq!(plain, unlinked(&xml));
    fx.refs("[]");
    assert_eq!(fx.render(0), plain);
    assert_eq!(note_opens(&plain), ["tei-note[n1]", "tei-note[n2]", "tei-note[n3]"], "{plain}");
}

/// A reference row with a back-link at `at`.
fn row_back(selector: &str, entry: &str, link: &str, at: &str, label: &str) -> String {
    format!(
        r##"{{"selector":"{selector}","entry":{entry},"link":{link},"back_link":{{"at":"{at}","text":"↩","label":"{label}"}}}}"##
    )
}

impl Fx {
    /// The back-link to the reference with `xml_id`, labelled `label`.
    fn back(&self, xml_id: &str, label: &str) -> String {
        format!(
            r##"<a class="datei-link-back" role="doc-backlink" href="#{}" aria-label="{label}">↩</a>"##,
            encoded(&self.durable(xml_id))
        )
    }
}

fn entry_number(n: usize) -> String {
    format!("<{ENTRY_NUMBER}>{n}</{ENTRY_NUMBER}>")
}

#[test]
fn an_end_back_link_closes_each_entry_and_points_at_its_reference() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.refs(&rows(&[row_back("tei-ptr", POINTER, NUMBER_START, "end", "Back to text")]));
    let html = fx.render(0);
    assert_eq!(
        inner(&html, "n1"),
        format!("{}First{}", entry_number(1), fx.back("r1", "Back to text")),
        "{html}"
    );
    assert_eq!(
        inner(&html, "n2"),
        format!("{}Second{}", entry_number(2), fx.back("r2", "Back to text")),
        "{html}"
    );
}

#[test]
fn a_back_link_label_names_the_entry_number() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.refs(&rows(&[row_back("tei-ptr", POINTER, NUMBER_START, "end", "Back to note {n}")]));
    let html = fx.render(0);
    assert_eq!(
        inner(&html, "n2"),
        format!("{}Second{}", entry_number(2), fx.back("r2", "Back to note 2")),
        "{html}"
    );
}

#[test]
fn a_back_link_text_and_label_render_escaped() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.refs(&format!(
        r##"[{{"selector":"tei-ptr","entry":{POINTER},"link":{NUMBER_START},"back_link":{{"at":"end","text":"<\"&>","label":"a \"b\" & <c>"}}}}]"##
    ));
    let html = fx.render(0);
    assert_eq!(
        inner(&html, "n1"),
        format!(
            r##"{}First<a class="datei-link-back" role="doc-backlink" href="#{}" aria-label="a &quot;b&quot; &amp; &lt;c&gt;">&lt;"&amp;&gt;</a>"##,
            entry_number(1),
            encoded(&fx.durable("r1"))
        ),
        "{html}"
    );
}

#[test]
fn a_start_back_link_follows_the_entry_number() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.refs(&rows(&[row_back("tei-ptr", POINTER, NUMBER_START, "start", "Back")]));
    let html = fx.render(0);
    assert_eq!(
        inner(&html, "n1"),
        format!("{}{}First", entry_number(1), fx.back("r1", "Back")),
        "{html}"
    );
}

#[test]
fn an_entry_with_two_references_links_back_to_the_first() {
    let xml = tei(
        r##"<p><ptr xml:id="r1" target="#n1"/><ptr xml:id="r2" target="#n2"/><ptr xml:id="r3" target="#n1"/></p>"##,
        NOTES,
    );
    let mut fx = page(&xml);
    fx.refs(&rows(&[row_back("tei-ptr", POINTER, NUMBER_START, "end", "Back")]));
    let html = fx.render(0);
    assert_eq!(
        inner(&html, "n1"),
        format!("{}First{}", entry_number(1), fx.back("r1", "Back")),
        "{html}"
    );
}

#[test]
fn a_back_link_points_at_the_first_reference_of_a_row_that_declares_one() {
    // Both orders: the `content` row without a back-link before and after
    // the number row with one.
    for xml in [
        r##"<p><ref xml:id="c1" target="#n1">word</ref><ptr xml:id="p1" target="#n1"/></p>"##,
        r##"<p><ptr xml:id="p1" target="#n1"/><ref xml:id="c1" target="#n1">word</ref></p>"##,
    ] {
        let mut fx = page(&tei(xml, NOTES));
        fx.refs(&rows(&[
            row("tei-ref", POINTER, CONTENT),
            row_back("tei-ptr", POINTER, NUMBER_START, "end", "Back"),
        ]));
        let html = fx.render(0);
        assert_eq!(
            inner(&html, "n1"),
            format!("{}First{}", entry_number(1), fx.back("p1", "Back")),
            "{html}"
        );
    }
}

#[test]
fn a_back_link_skips_a_reference_in_a_hidden_text_item() {
    let xml = tei(
        r##"<div type="a"><p><ptr xml:id="r1" target="#n1"/></p></div>
<div type="b"><p><ptr xml:id="r2" target="#n1"/></p></div>"##,
        NOTES,
    );
    let layout: &[&[&str]] = &[&["a"], &["b"], &["fn"]];
    let slots = [div("a", "a").hideable(), div("b", "b"), footnotes("fn")];
    let mut fx = fixture(&xml, layout, &slots);
    fx.refs(&rows(&[row_back("tei-ptr", POINTER, NUMBER_START, "end", "Back")]));
    let html = fx.render_with(
        0,
        &[],
        &RequestParams::from_query_map(&HashMap::from([("hide-slot".into(), "a".into())])),
        None,
        &EntityLinks::default(),
    );
    assert_eq!(
        inner(&html, "n1"),
        format!("{}First{}", entry_number(1), fx.back("r2", "Back")),
        "{html}"
    );
}

#[test]
fn entries_in_one_note_group_each_carry_their_own_back_link() {
    let xml = tei(
        BASE,
        r##"<noteGrp><note xml:id="n1">First</note><note xml:id="n2">Second</note></noteGrp>"##,
    );
    let mut fx = page(&xml);
    fx.refs(&rows(&[row_back("tei-ptr", POINTER, NUMBER_START, "end", "Back")]));
    let html = fx.render(0);
    assert_eq!(
        inner(&html, "n1"),
        format!("{}First{}", entry_number(1), fx.back("r1", "Back")),
        "{html}"
    );
    assert_eq!(
        inner(&html, "n2"),
        format!("{}Second{}", entry_number(2), fx.back("r2", "Back")),
        "{html}"
    );
}

/// A pointer row linking its number, held where `condition` does.
fn numbered_when(condition: &str) -> String {
    format!(
        r##"[{{"selector":"tei-ptr","entry":{{"type":"pointer"}},"link":{NUMBER_START},"condition":{}}}]"##,
        serde_json::Value::from(condition)
    )
}

/// `r1` is numbered only while toggle `x` is `on`; `r2` always.
const R1_WHEN_ON: &str = r#"param("datei-x") == "on" || attr("xml:id") != "r1""#;

impl Fx {
    /// A checkbox toggle `x`, its states `off` and `on`.
    fn define_toggle(&mut self) {
        let toggles = serde_json::to_string(&[Toggle {
            name: "x".into(),
            label: "X".into(),
            options: vec![ToggleOption::new("on", "On")],
            default: None,
        }])
        .expect("toggles");
        self.set(ViewConfigKey::ViewToggles, &toggles);
    }

    /// Unit 0 with toggle `x` in `state`, its params resolved as the
    /// presenter and the preview resolve them.
    fn render_state(&self, state: &str, links: &EntityLinks) -> String {
        self.render_query(&[("datei-x", state)], links)
    }

    /// Unit 0 with the query `pairs`, its params resolved as the presenter
    /// and the preview resolve them.
    fn render_query(&self, pairs: &[(&str, &str)], links: &EntityLinks) -> String {
        let query: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let carried = self.db.carried_query(self.view, &query).expect("carried");
        let params = carried.overlay(&RequestParams::from_query_map(&query));
        self.render_with(0, &[], &params, None, links)
    }
}

#[test]
fn a_toggle_removes_a_reference_from_the_numbering_and_the_rest_stay_dense() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.define_toggle();
    fx.refs(&numbered_when(R1_WHEN_ON));
    let links = EntityLinks::presenter("/0002", view_names(&fx));
    let on = fx.render_state("on", &links);
    assert_eq!(inner(&on, "r1"), fx.number("n1", 1), "{on}");
    assert_eq!(inner(&on, "r2"), fx.number("n2", 2), "{on}");
    let off = fx.render_state("off", &links);
    assert_eq!(inner(&off, "r1"), "", "{off}");
    assert_eq!(inner(&off, "r2"), fx.number("n2", 1), "{off}");
}

#[test]
fn the_preview_and_the_presenter_render_the_same_references_in_every_toggle_state() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.define_toggle();
    fx.refs(&numbered_when(R1_WHEN_ON));
    for state in ["off", "on"] {
        let preview = fx.render_state(state, &EntityLinks::preview("0002"));
        let presenter = fx.render_state(state, &EntityLinks::presenter("/0002", view_names(&fx)));
        assert_eq!(
            inner(&preview, "r2"),
            fx.number("n2", if state == "on" { 2 } else { 1 }),
            "{state}: {preview}"
        );
        assert_eq!(preview, presenter, "{state}");
    }
}

/// A `ptr` pointer row numbering at the start, linking back with `text`,
/// held where `condition` does (`None`: everywhere).
fn ptr_back_row(text: &str, condition: Option<&str>) -> String {
    let condition = condition
        .map(|c| format!(r#","condition":{}"#, serde_json::Value::from(c)))
        .unwrap_or_default();
    format!(
        r##"{{"selector":"tei-ptr","entry":{POINTER},"link":{NUMBER_START},"back_link":{{"at":"end","text":"{text}","label":"Back"}}{condition}}}"##
    )
}

impl Fx {
    /// The back-link with `text` to the reference with `xml_id` on the page.
    fn back_text(&self, xml_id: &str, text: &str) -> String {
        format!(
            r##"<a class="datei-link-back" role="doc-backlink" href="#{}" aria-label="Back">{text}</a>"##,
            encoded(&self.durable(xml_id))
        )
    }
}

#[test]
fn a_pair_the_condition_drops_does_not_come_back_as_a_back_link() {
    let xml = tei(r##"<p><ptr xml:id="r1" target="#n1 #n2"/></p>"##, NOTES);
    let mut fx = page(&xml);
    fx.refs(&rows(&[ptr_back_row("↩", Some(r#"entryAttr("xml:id") == "n1""#))]));
    let html = fx.render(0);
    assert_eq!(inner(&html, "r1"), fx.number("n1", 1), "{html}");
    assert_eq!(
        inner(&html, "n1"),
        format!("{}First{}", entry_number(1), fx.back_text("r1", "↩")),
        "{html}"
    );
    assert_eq!(note_opens(&html), ["tei-note[n1]:1"], "{html}");
}

#[test]
fn a_referrer_links_back_with_the_row_that_decides_it() {
    // `r1` has two destinations, so its entries find it as their referrer.
    let xml = tei(r##"<p><ptr xml:id="r1" target="#n1 #n2"/></p>"##, NOTES);
    let mut fx = page(&xml);
    fx.refs(&rows(&[ptr_back_row("A", Some("false")), ptr_back_row("B", None)]));
    let html = fx.render(0);
    assert_eq!(inner(&html, "n1"), format!("First{}", fx.back_text("r1", "B")), "{html}");
    assert_eq!(inner(&html, "n2"), format!("Second{}", fx.back_text("r1", "B")), "{html}");
}

impl Fx {
    /// A table slot below the grid painting every `ptr` of the unit as a
    /// `node` part.
    fn add_ptr_table(&mut self) {
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| {
                let conn = tx.conn();
                let table = dt_tables::create_table(conn, view, "ptrs")?;
                dt_tables::save_definition(
                    conn,
                    table,
                    &DtTableDef {
                        name: "ptrs".into(),
                        containment_path: None,
                        file_ids_json: DtFileSelection::All.to_json(),
                        restrict_to_current_chunk: true,
                        condition: "true".into(),
                        style_json: None,
                        rows: vec![DtRowDef {
                            name: "node".into(),
                            picker_element: "ptr".into(),
                            filter_json: None,
                            condition: "true".into(),
                            style_json: None,
                            level: None,
                            cells: vec![DtCellDef {
                                condition: "true".into(),
                                value_json: Some(r#"[{"type":"node"}]"#.into()),
                                style_json: None,
                            }],
                        }],
                    },
                )?;
                let slot = page_setup::create_slot(
                    conn,
                    view,
                    "ptrs",
                    SlotKind::Table,
                    page_setup::SlotFlags::default(),
                    "",
                    None,
                )?;
                page_setup::set_slot_kind(conn, slot, SlotKind::Table, Some(table))?;
                let rows = page_setup::list_grid_items(conn, view)?
                    .iter()
                    .map(|item| item.row_index)
                    .max()
                    .unwrap_or_default();
                page_setup::add_row_below(conn, view, rows)?;
                let item = page_setup::list_grid_items(conn, view)?
                    .into_iter()
                    .find(|item| item.row_index == rows + 1)
                    .expect("new row");
                page_setup::bind_item_to_slot(conn, item.id, Some(slot))
            })
            .expect("table");
    }
}

#[test]
fn an_element_no_row_decides_in_a_table_node_part_is_no_referrer() {
    // The text slot shows `r1` alone; the table paints `r1` and `r2`.
    let xml = tei(
        r##"<div type="a"><p><ptr xml:id="r1" target="#n1"/></p></div><div type="t"><p><ptr xml:id="r2" target="#n2"/></p></div>"##,
        NOTES,
    );
    let mut fx = fixture(&xml, &[&["a"], &["fn"]], &[div("a", "a"), footnotes("fn")]);
    fx.add_ptr_table();
    let links = EntityLinks::presenter("/0002", view_names(&fx));
    let r2_back = format!(
        r#"<a class="datei-link-back" role="doc-backlink" href="{}" aria-label="Back">↩</a>"#,
        fx.landing("r2")
    );
    // Without the condition `r2` refers to `n2` from the table.
    fx.refs(&rows(&[ptr_back_row("↩", None)]));
    let every = fx.render_with(0, &[], &RequestParams::default(), None, &links);
    assert_eq!(inner(&every, "n2"), format!("Second{r2_back}"), "{every}");
    fx.refs(&rows(&[ptr_back_row("↩", Some(r#"attr("xml:id") != "r2""#))]));
    let html = fx.render_with(0, &[], &RequestParams::default(), None, &links);
    assert_eq!(
        inner(&html, "n1"),
        format!("{}First{}", entry_number(1), fx.back_text("r1", "↩")),
        "{html}"
    );
    assert_eq!(inner(&html, "n2"), "Second", "{html}");
}

/// `<cb/>`s inside one unit: `r1` after `cb` `a`, `r2` after `cb` `b`.
const COLUMNS: &str =
    r##"<p><cb n="a"/><ptr xml:id="r1" target="#n1"/><cb n="b"/><ptr xml:id="r2" target="#n2"/></p>"##;

#[test]
fn a_reference_condition_reads_the_milestone_before_the_element() {
    let mut fx = page(&tei(COLUMNS, NOTES));
    fx.refs(&numbered_when(r#"milestone("cb", "n") == "b""#));
    let html = fx.render(0);
    assert_eq!(inner(&html, "r1"), "", "{html}");
    assert_eq!(inner(&html, "r2"), fx.number("n2", 1), "{html}");
}

#[test]
fn a_reference_condition_reads_the_file_name_and_the_chunk_index() {
    let mut fx = page(&tei(BASE, NOTES));
    fx.refs(&numbered_when(
        r#"file.name == "d.xml" && chunk.index == 0 && attr("xml:id") == "r2""#,
    ));
    let html = fx.render(0);
    assert_eq!(inner(&html, "r1"), "", "{html}");
    assert_eq!(inner(&html, "r2"), fx.number("n2", 1), "{html}");
}

/// `r1` → `n1`, `r2` → `n2` under the pointer row; `r3` → `n3` under no row.
const ACTIVE_INACTIVE_UNREACHED: &str =
    r##"<p><ptr xml:id="r1" target="#n1"/><ptr xml:id="r2" target="#n2"/><ref xml:id="r3" target="#n3"/></p>"##;

#[test]
fn an_entry_reached_only_by_an_inactive_reference_renders_under_neither_setting() {
    for (slot, expected) in [
        (footnotes("fn"), &["tei-note[n2]:1", "tei-note[n3]"][..]),
        (footnotes("fn").hiding_unreached(), &["tei-note[n2]:1"][..]),
    ] {
        let mut fx = fixture(
            &tei(ACTIVE_INACTIVE_UNREACHED, NOTES),
            &[&["text"], &["fn"]],
            &[body("text"), slot],
        );
        fx.define_toggle();
        fx.refs(&numbered_when(R1_WHEN_ON));
        let off = fx.render_state("off", &EntityLinks::default());
        assert_eq!(note_opens(&off), expected, "{off}");
    }
}

#[test]
fn an_entry_reached_by_a_content_or_a_sign_row_renders_under_both_settings() {
    let xml = tei(
        r##"<p><ref xml:id="c1" target="#n1">word</ref><ptr xml:id="s1" target="#n2"/></p>"##,
        NOTES,
    );
    for slot in [footnotes("fn"), footnotes("fn").hiding_unreached()] {
        let mut fx = fixture(&xml, &[&["text"], &["fn"]], &[body("text"), slot]);
        fx.refs(&rows(&[row("tei-ref", POINTER, CONTENT), row("tei-ptr", POINTER, SIGN_START)]));
        let html = fx.render(0);
        assert_eq!(note_opens(&html), ["tei-note[n1]", "tei-note[n2]"], "{html}");
    }
}

#[test]
fn a_hidden_footnote_slot_keeps_the_numbers_of_the_active_references() {
    let xml = tei(ACTIVE_INACTIVE_UNREACHED, NOTES);
    let layout: &[&[&str]] = &[&["text"], &["fn"]];
    let slots = [body("text"), footnotes("fn").hideable().hiding_unreached()];
    let mut fx = fixture(&xml, layout, &slots);
    fx.define_toggle();
    fx.refs(&numbered_when(R1_WHEN_ON));
    let links = EntityLinks::default();
    let hidden = fx.render_query(&[("datei-x", "off"), ("hide-slot", "fn")], &links);
    assert_eq!(inner(&hidden, "r2"), fx.number("n2", 1), "{hidden}");
    let shown = fx.render_query(&[("datei-x", "off")], &links);
    assert_eq!(note_opens(&shown), ["tei-note[n2]:1"], "{shown}");
}

#[test]
fn an_entry_only_a_row_the_deciding_row_shadows_names_follows_the_unreached_setting() {
    // Row 1 decides `r1`; row 2, which matches it too, would name `n3`, which
    // only `r2` points at and no row matches.
    let shadowed = r##"{"type":"id_rule","pattern":"^r1$","replacement":"n3"}"##;
    for (slot, expected) in [
        (footnotes("fn"), &["tei-note[n1]:1", "tei-note[n3]"][..]),
        (footnotes("fn").hiding_unreached(), &["tei-note[n1]:1"][..]),
    ] {
        let mut fx = fixture(
            &tei(
                r##"<p><ptr xml:id="r1" target="#n1"/><ref xml:id="r2" target="#n3"/></p>"##,
                NOTES,
            ),
            &[&["text"], &["fn"]],
            &[body("text"), slot],
        );
        fx.refs(&rows(&[
            row("tei-ptr", POINTER, NUMBER_START),
            row("tei-ptr", shadowed, NUMBER_START),
        ]));
        let html = fx.render(0);
        assert_eq!(note_opens(&html), expected, "{html}");
    }
}

/// The text of `fragment` without its tags and without the number and sign
/// links, whose text a reference adds.
fn text_outside_links(fragment: &str) -> String {
    let links = regex::Regex::new(r#"<a class="datei-link-(number|sign)"[^>]*>[^<]*</a>"#).expect("links");
    let tags = regex::Regex::new(r"<[^>]+>").expect("tags");
    tags.replace_all(&links.replace_all(fragment, ""), "").into_owned()
}

#[test]
fn the_text_of_a_unit_is_the_same_in_every_toggle_state() {
    let xml = tei(
        r##"<p xml:id="p">one <ptr xml:id="r1" target="#n1"/> two <ptr xml:id="r2" target="#n2"/></p>"##,
        NOTES,
    );
    let mut fx = page(&xml);
    fx.define_toggle();
    fx.refs(&numbered_when(R1_WHEN_ON));
    let links = EntityLinks::presenter("/0002", view_names(&fx));
    let on = fx.render_state("on", &links);
    let off = fx.render_state("off", &links);
    assert_ne!(on, off);
    let text = text_outside_links(inner(&on, "p"));
    assert_eq!(text.split_whitespace().collect::<Vec<_>>(), ["one", "two"]);
    assert_eq!(text_outside_links(inner(&off, "p")), text);
}

/// A Keller-shaped unit: `ptr` notes and variant anchors whose id names an
/// `app` of the apparatus, each `app` read by the witnesses of its `rdg`.
const KELLER_TEXT: &str = r##"<p>a<anchor type="variant" xml:id="ref.to.a1"/> b <ptr xml:id="p1" target="#n1"/> c<anchor type="variant" xml:id="ref.to.a2"/> d <ptr xml:id="p2" target="#n2"/> e<anchor type="variant" xml:id="ref.to.a3"/></p>"##;

const KELLER_BACK: &str = r##"<div type="notes"><note xml:id="n1">Note one</note><note xml:id="n2">Note two</note></div><div type="apparatus"><listApp><app xml:id="a1" target="#ref.to.a1"><rdg wit="#H1 #GW">x</rdg></app><app xml:id="a2" target="#ref.to.a2"><rdg wit="#H1">y</rdg></app><app xml:id="a3" target="#ref.to.a3"><rdg wit="#GW">z</rdg></app></listApp></div>"##;

/// Each reference of [`KELLER_TEXT`] in text order: its id, its entry, and
/// whether it is a variant anchor.
const KELLER_REFS: [(&str, &str, bool); 5] = [
    ("ref.to.a1", "a1", true),
    ("p1", "n1", false),
    ("ref.to.a2", "a2", true),
    ("p2", "n2", false),
    ("ref.to.a3", "a3", true),
];

/// The witnesses of each `app` of [`KELLER_BACK`].
fn keller_witnesses(app: &str) -> &'static [&'static str] {
    match app {
        "a1" => &["H1", "GW"],
        "a2" => &["H1"],
        _ => &["GW"],
    }
}

impl Fx {
    /// The *anzeige* and *varianten* toggles and Keller's two rows.
    fn configure_keller(&mut self) {
        let toggle = |name: &str, options: &[&str]| Toggle {
            name: name.into(),
            label: name.into(),
            options: options.iter().map(|o| ToggleOption::new(*o, *o)).collect(),
            default: Some("all".into()),
        };
        let toggles = serde_json::to_string(&[
            toggle("anzeige", &["all", "vars", "com", "read"]),
            toggle("varianten", &["all", "H1", "GW"]),
        ])
        .expect("toggles");
        self.set(ViewConfigKey::ViewToggles, &toggles);
        let rows = serde_json::json!([
            {
                "selector": "tei-ptr",
                "entry": {"type": "pointer"},
                "link": {"type": "number", "at": "start"},
                "condition": r#"param("datei-anzeige") == "all" || param("datei-anzeige") == "com""#,
            },
            {
                "selector": r#"tei-anchor[data-type="variant"]"#,
                "entry": {"type": "id_rule", "pattern": r"^ref\.to\.(.+)$", "replacement": "$1"},
                "link": {"type": "number", "at": "start"},
                "condition": r##"(param("datei-anzeige") == "all" || param("datei-anzeige") == "vars")
  && (param("datei-varianten") == "all"
      || hasDescendantToken("entry", "rdg", "wit", "#" + param("datei-varianten")))"##,
            },
        ]);
        self.refs(&rows.to_string());
    }
}

#[test]
fn every_keller_state_numbers_its_active_references_densely_and_lists_their_entries() {
    let mut fx = page(&tei(KELLER_TEXT, KELLER_BACK));
    fx.configure_keller();
    let links = EntityLinks::presenter("/0002", view_names(&fx));
    for anzeige in ["all", "vars", "com", "read"] {
        for varianten in ["all", "H1", "GW"] {
            let html = fx.render_query(&[("datei-anzeige", anzeige), ("datei-varianten", varianten)], &links);
            let active = |entry: &str, variant: bool| {
                if variant {
                    matches!(anzeige, "all" | "vars")
                        && (varianten == "all" || keller_witnesses(entry).contains(&varianten))
                } else {
                    matches!(anzeige, "all" | "com")
                }
            };
            let mut entries = Vec::new();
            for (reference, entry, variant) in KELLER_REFS {
                let expected = if active(entry, variant) {
                    entries.push(entry);
                    fx.number(entry, entries.len())
                } else {
                    String::new()
                };
                assert_eq!(inner(&html, reference), expected, "{anzeige}/{varianten} {reference}: {html}");
            }
            let listed: Vec<String> = entries
                .iter()
                .enumerate()
                .map(|(i, entry)| {
                    let name = if entry.starts_with('a') { "app" } else { "note" };
                    format!("tei-{name}[{entry}]:{}", i + 1)
                })
                .collect();
            assert_eq!(opens(&html, &["tei-note", "tei-app"]), listed, "{anzeige}/{varianten}: {html}");
        }
    }
}
