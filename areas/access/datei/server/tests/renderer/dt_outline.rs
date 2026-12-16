//! A table whose rows carry levels renders as a collapsible outline:
//! each firing nests under the closest preceding firing of a lower
//! level, branches hold their children in a `<details>` that opens
//! along the displayed unit, and the link to that unit marks itself
//! current; a unit without an entry of its own marks its section current.

#![allow(clippy::disallowed_methods)]

use datei_store_build::ir::dt_file_selection::DtFileSelection;
use datei_store_build::ir::dt_tables::{self, DtCellDef, DtRowDef, DtTableDef};
use datei_store_build::ir::types::{SlotKind, SlotPickerAttribute, SlotPickerAttributeOp};
use datei_store_build::ir::view_config::{self, ViewConfigKey};
use datei_store_build::ir::view_files::ViewFileKind;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::{page_setup, IrDb, IrError, ViewId};
use tempfile::TempDir;

use crate::support;
use crate::support::render::RenderExt;

/// A lead paragraph outside every chapter, then two chapters (the
/// view's units), each a heading with paragraphs and one `<hi>`.
const DOC: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<p xml:id="p0">lead</p>
<div type="chapter" xml:id="C1"><head xml:id="h1">One</head><p xml:id="a">a</p><p xml:id="b"><hi xml:id="x">b</hi></p></div>
<div type="chapter" xml:id="C2"><head xml:id="h2">Two</head><p xml:id="c">c</p></div>
</body></text></TEI>"##;

const LINK: &str =
    r#"[{"type":"link","href":[{"type":"unit_link"}],"text":[{"type":"attribute_ref","attribute":"xml:id"}]}]"#;

struct Fixture {
    db: IrDb,
    view: ViewId,
    _tmp: TempDir,
}

/// A container view over the chapters, painting one table whose rows are
/// `(name, element, level)`, each with one cell: a unit link texted by
/// the node's `xml:id`.
fn fixture(rows: &[(&str, &str, Option<i64>)]) -> Fixture {
    fixture_in_cells(rows, 1)
}

/// [`fixture`] with the table bound to `grid_cells` cells of the one page.
fn fixture_in_cells(rows: &[(&str, &str, Option<i64>)], grid_cells: usize) -> Fixture {
    let rows: Vec<_> = rows
        .iter()
        .map(|&(name, element, level)| (name, element, level, "true"))
        .collect();
    fixture_full(DOC, &rows, grid_cells)
}

/// The view over `doc`, whose rows are `(name, element, level, condition)`.
fn fixture_full(doc: &str, rows: &[(&str, &str, Option<i64>, &str)], grid_cells: usize) -> Fixture {
    let tmp = TempDir::new().unwrap();
    let mut db = IrDb::open(&tmp.path().join(".tei-ir.sqlite")).unwrap();
    let view = db.ensure_view("v").unwrap();
    let sf = db
        .register_source_file(
            &datei_store_build::files::LogicalPath::new("d.xml").unwrap(),
            "d.xml",
            ViewFileKind::Tei,
        )
        .unwrap();
    db.load_source_file(sf, doc, &datei_store_build::odd::conflict::ConflictMap::default())
        .unwrap();
    db.bind_view_file(view, sf, ViewFileKind::Tei, 0).unwrap();
    db.with_lifecycle_tx(|tx| {
        view_config::set::<String>(tx, view, &ViewConfigKey::ViewChunking, &"container".into())?;
        view_config::set::<String>(tx, view, &ViewConfigKey::ContainerElement, &"div".into())?;
        let filter = vec![SlotPickerAttribute {
            attr: "type".into(),
            op: SlotPickerAttributeOp::Eq,
            value: Some("chapter".into()),
        }];
        view_config::set::<String>(
            tx,
            view,
            &ViewConfigKey::ContainerFilterJson,
            &serde_json::to_string(&filter).unwrap(),
        )?;
        support::seed_default_with_main_text_slot(tx.conn(), view)?;
        let table = dt_tables::create_table(tx.conn(), view, "toc")?;
        dt_tables::save_definition(
            tx.conn(),
            table,
            &DtTableDef {
                name: "toc".into(),
                containment_path: None,
                file_ids_json: DtFileSelection::All.to_json(),
                restrict_to_current_chunk: false,
                condition: "true".into(),
                style_json: None,
                rows: rows
                    .iter()
                    .map(|(name, element, level, condition)| DtRowDef {
                        name: (*name).into(),
                        picker_element: (*element).into(),
                        filter_json: None,
                        condition: (*condition).into(),
                        style_json: None,
                        level: *level,
                        cells: vec![DtCellDef {
                            condition: "true".into(),
                            value_json: Some(LINK.into()),
                            style_json: None,
                        }],
                    })
                    .collect(),
            },
        )?;
        let slot = page_setup::create_slot(
            tx.conn(),
            view,
            "table",
            SlotKind::Table,
            page_setup::SlotFlags::default(),
            "",
            None,
        )?;
        page_setup::set_slot_kind(tx.conn(), slot, SlotKind::Table, Some(table))?;
        let row = page_setup::list_grid_items(tx.conn(), view)?[0].row_index;
        for _ in 1..grid_cells {
            page_setup::insert_item_in_row(tx.conn(), view, row, page_setup::InsertPosition::Right)?;
        }
        for item in page_setup::list_grid_items(tx.conn(), view)? {
            page_setup::bind_item_to_slot(tx.conn(), item.id, Some(slot))?;
        }
        Ok::<(), IrError>(())
    })
    .unwrap();
    db.rebuild_route_map(view).unwrap();
    db.materialise_layer_b_identity(view).unwrap();
    Fixture { db, view, _tmp: tmp }
}

impl Fixture {
    fn render(&self, position: usize) -> String {
        self.db.render_html_for_chunk(self.view, position).unwrap()
    }
}

/// Headings at level 1, paragraphs at level 2.
fn two_levels() -> Fixture {
    fixture(&[("head", "head", Some(1)), ("para", "p", Some(2))])
}

/// The table's markup, from its `<div class="datei-table datei-table-toc">` on.
fn table(html: &str) -> &str {
    &html[html.find(r#"<div class="datei-table datei-table-toc">"#).unwrap()..]
}

/// The text of every `<a>` in the table, in order.
fn link_texts(html: &str) -> Vec<String> {
    table(html)
        .split("<a ")
        .skip(1)
        .map(|a| {
            let after = a.split_once('>').unwrap().1;
            after.split_once("</a>").unwrap().0.to_string()
        })
        .collect()
}

#[test]
fn a_branch_holds_its_children_in_details_and_a_leaf_is_a_plain_row() {
    let html = two_levels().render(0);
    let t = table(&html);
    // h1 holds a and b; h2 holds c; p0 comes first, level 2 with nothing
    // lower before it, so it is a top-level leaf.
    assert!(
        t.starts_with(r#"<div class="datei-table datei-table-toc"><div class="datei-table-row datei-table-row-para">"#),
        "{t}"
    );
    let branch = t.split(r#"<div class="datei-table-branch">"#).nth(1).unwrap();
    assert!(
        branch.starts_with(
            r#"<div class="datei-table-row datei-table-row-head" id="datei-table-toc-r1"><span class="datei-table-cell datei-table-cell-head-1" id="datei-table-toc-r1-c1">"#
        ),
        "{branch}"
    );
    let (_, rest) = branch
        .split_once(r#"<summary aria-labelledby="datei-table-toc-r1-c1"></summary>"#)
        .unwrap();
    let children = rest.split_once("</details>").unwrap().0;
    assert_eq!(
        children
            .matches(r#"<div class="datei-table-row datei-table-row-para">"#)
            .count(),
        2
    );
    assert!(!children.contains("datei-table-branch"), "{children}");
    assert_eq!(t.matches("<details").count(), 2);
}

#[test]
fn a_jump_of_levels_nests_directly() {
    let f = fixture(&[("head", "head", Some(1)), ("emph", "hi", Some(3))]);
    let html = f.render(0);
    let t = table(&html);
    assert_eq!(t.matches("<details").count(), 1, "{t}");
    let inside = t.split_once("</summary>").unwrap().1;
    assert!(inside.contains("datei-table-row-emph"), "{inside}");
}

#[test]
fn a_first_firing_at_a_deeper_level_is_top_level() {
    let f = fixture(&[("head", "head", Some(1)), ("para", "p", Some(2))]);
    let html = f.render(0);
    let t = table(&html);
    let lead = t.split(r#"<div class="datei-table-branch">"#).next().unwrap();
    assert!(lead.contains("datei-table-row-para"), "{lead}");
    assert!(!lead.contains("<details"), "{lead}");
}

#[test]
fn a_table_without_levels_renders_flat_rows() {
    let f = fixture(&[("head", "head", None), ("para", "p", None)]);
    let html = f.render(0);
    let t = table(&html);
    assert!(!t.contains("datei-table-branch") && !t.contains("<details"), "{t}");
    assert!(
        t.starts_with(
            r#"<div class="datei-table datei-table-toc"><div class="datei-table-row datei-table-row-para"><span"#
        ),
        "{t}"
    );
}

/// Every `id="…"` value in `html`, in order.
fn ids(html: &str) -> Vec<&str> {
    html.split(" id=\"")
        .skip(1)
        .map(|rest| rest.split_once('"').unwrap().0)
        .collect()
}

#[test]
fn a_summary_holds_no_link_and_is_labelled_by_its_rows_cells() {
    let html = two_levels().render(0);
    let t = table(&html);
    let summaries: Vec<&str> = t.split("<summary").skip(1).collect();
    assert_eq!(summaries.len(), 2);
    for s in summaries {
        let (head, _) = s.split_once("</summary>").unwrap();
        assert!(!head.contains("<a"), "{head}");
        let labels = head.split_once("aria-labelledby=\"").unwrap().1.split_once('"').unwrap().0;
        for label in labels.split(' ') {
            assert!(
                t.contains(&format!(
                    r#"<span class="datei-table-cell datei-table-cell-head-1" id="{label}">"#
                )),
                "{label}"
            );
        }
    }
}

#[test]
fn a_summary_lists_every_cell_of_its_row_separated_by_spaces() {
    let mut f = fixture(&[("head", "head", Some(1)), ("para", "p", Some(2))]);
    let view = f.view;
    f.db.with_lifecycle_tx(|tx| {
        let table = dt_tables::list_tables(tx.conn(), view)?[0].id;
        let mut def = dt_tables::get_definition(tx.conn(), table)?.unwrap();
        let cell = def.rows[0].cells[0].clone();
        def.rows[0].cells.push(cell);
        dt_tables::save_definition(tx.conn(), table, &def)?;
        Ok::<(), IrError>(())
    })
    .unwrap();
    let html = f.render(0);
    assert!(
        table(&html).contains(r#"<summary aria-labelledby="datei-table-toc-r1-c1 datei-table-toc-r1-c2">"#),
        "{}",
        table(&html)
    );
}

#[test]
fn the_same_table_in_two_grid_cells_keeps_every_id_unique_and_resolvable() {
    let html = fixture_in_cells(&[("head", "head", Some(1)), ("para", "p", Some(2))], 2).render(0);
    let all = ids(&html);
    let mut distinct = all.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(all.len(), distinct.len(), "{all:?}");
    let tables: Vec<&str> = html.split(r#"<div class="datei-table datei-table-toc">"#).skip(1).collect();
    assert_eq!(tables.len(), 2);
    for t in tables {
        let own = ids(t);
        for summary in t.split("<summary aria-labelledby=\"").skip(1) {
            let labels = summary.split_once('"').unwrap().0;
            for label in labels.split(' ') {
                assert!(own.contains(&label), "{label} not in {own:?}");
            }
        }
    }
}

#[test]
fn the_displayed_units_ancestor_branches_open_and_the_others_stay_closed() {
    let f = two_levels();
    // Position 0 is chapter 1, which holds h1 and its paragraphs.
    let first = f.render(0);
    let t = table(&first);
    let details: Vec<&str> = t.split("<details").skip(1).collect();
    assert!(details[0].starts_with(" open>"), "{t}");
    assert!(details[1].starts_with('>'), "{t}");
    let second = f.render(1);
    let details: Vec<&str> = table(&second).split("<details").skip(1).collect();
    assert!(details[0].starts_with('>'), "{second}");
    assert!(details[1].starts_with(" open>"), "{second}");
}

#[test]
fn the_link_to_the_displayed_unit_is_marked_current() {
    let f = two_levels();
    let html = f.render(1);
    let t = table(&html);
    // Only h2 and c lie in chapter 2.
    assert_eq!(t.matches(r#"aria-current="page""#).count(), 2, "{t}");
    assert_eq!(t.matches(r#"<datei-link class="datei-link-current">"#).count(), 2);
    for id in ["h2", "c"] {
        assert!(t.contains(&format!(r#"aria-current="page">{id}</a>"#)), "{id}: {t}");
    }
    let first = f.render(0);
    assert_eq!(link_texts(&first).len(), 5, "p0 has no unit link, so its anchor is absent");
}

/// Six chapters (units 0–5): headings on units 1 and 3 only, sections
/// (`<hi>`) on units 1 and 4, and a loose heading outside every chapter
/// between units 1 and 2.
const GAPS: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><text><body>
<div type="chapter" xml:id="C0"><p xml:id="z">z</p></div>
<div type="chapter" xml:id="C1"><head xml:id="h1">One</head><p><hi xml:id="s1">s</hi><hi xml:id="s2">t</hi></p></div>
<head xml:id="hx">loose</head>
<div type="chapter" xml:id="C2"><p xml:id="b">b</p></div>
<div type="chapter" xml:id="C3"><head xml:id="h3">Three</head></div>
<div type="chapter" xml:id="C4"><p><hi xml:id="s4">u</hi></p></div>
<div type="chapter" xml:id="C5"><p xml:id="d">d</p></div>
</body></text></TEI>"##;

/// Headings at level 1 and sections at level 2 over [`GAPS`]; the section
/// row's condition is `sections`.
fn gaps(sections: &str) -> Fixture {
    fixture_full(GAPS, &[("head", "head", Some(1), "true"), ("sec", "hi", Some(2), sections)], 1)
}

/// The `href` the table paints for the node with `xml_id`.
fn href_of<'a>(html: &'a str, xml_id: &str) -> &'a str {
    let end = html
        .find(&format!(">{xml_id}</a>"))
        .unwrap_or_else(|| panic!("{xml_id}: {html}"));
    let start = html[..end].rfind("href=\"").unwrap() + "href=\"".len();
    &html[start..start + html[start..].find('"').unwrap()]
}

/// The `<datei-link>` around the anchor texted `xml_id`.
fn link_of<'a>(html: &'a str, xml_id: &str) -> &'a str {
    let end = html.find(&format!(">{xml_id}</a></datei-link>")).unwrap() + format!(">{xml_id}</a></datei-link>").len();
    let start = html[..end].rfind("<datei-link").unwrap();
    &html[start..end]
}

fn current_link(html: &str, xml_id: &str, aria: &str) -> String {
    format!(
        r#"<datei-link class="datei-link-current"><a href="{}" aria-current="{aria}">{xml_id}</a></datei-link>"#,
        href_of(html, xml_id)
    )
}

#[test]
fn on_a_unit_between_two_entries_the_last_entry_before_it_is_current_as_location() {
    let html = gaps("true").render(2);
    let t = table(&html);
    assert_eq!(link_of(t, "s2"), current_link(t, "s2", "location"), "{t}");
    assert_eq!(t.matches("datei-link-current").count(), 1, "{t}");
    // h1's branch holds s2 and renders open.
    let h1_branch = t.split("<details").nth(1).unwrap();
    assert!(h1_branch.starts_with(" open>"), "{t}");
    assert!(h1_branch.contains(">s2</a>"), "{t}");
}

#[test]
fn a_unit_holding_several_entries_marks_each_current_as_page() {
    let html = gaps("true").render(1);
    let t = table(&html);
    for id in ["h1", "s1", "s2"] {
        assert_eq!(link_of(t, id), current_link(t, id, "page"), "{id}: {t}");
    }
    assert_eq!(t.matches("datei-link-current").count(), 3, "{t}");
}

#[test]
fn a_row_whose_condition_fails_takes_no_part_in_the_current_entry() {
    // The failing section s4 lies on unit 4, after h3 on unit 3.
    let html = gaps("false").render(5);
    let t = table(&html);
    assert_eq!(link_of(t, "h3"), current_link(t, "h3", "location"), "{t}");
    assert_eq!(t.matches("datei-link-current").count(), 1, "{t}");
}

#[test]
fn a_row_without_a_unit_position_takes_no_part_in_the_current_entry() {
    // hx, outside every chapter, fires between h1 and h3.
    let f = fixture_full(GAPS, &[("head", "head", Some(1), "true")], 1);
    let html = f.render(4);
    let t = table(&html);
    assert_eq!(link_of(t, "h3"), current_link(t, "h3", "location"), "{t}");
    assert_eq!(t.matches("datei-link-current").count(), 1, "{t}");
}

/// `markup` with `T` standing for the file token of the durable ids.
fn with_token(html: &str, markup: &str) -> String {
    let href = href_of(html, "h1");
    let token = &href["?at=".len()..href.find('~').unwrap()];
    markup.replace("{T}", token)
}

fn row(name: &str, id: &str) -> String {
    format!(
        r#"<div class="datei-table-row datei-table-row-{name}"><span class="datei-table-cell datei-table-cell-{name}-1"><datei-link><a href="?at={{T}}~{id}">{id}</a></datei-link></span></div>"#
    )
}

const LOOSE: &str = r#"<div class="datei-table-row datei-table-row-head"><span class="datei-table-cell datei-table-cell-head-1"><datei-link>hx</datei-link></span></div>"#;

fn branch(r: usize, id: &str, children: &str) -> String {
    format!(
        r#"<div class="datei-table-branch"><div class="datei-table-row datei-table-row-head" id="datei-table-toc-r{r}"><span class="datei-table-cell datei-table-cell-head-1" id="datei-table-toc-r{r}-c1"><datei-link><a href="?at={{T}}~{id}">{id}</a></datei-link></span></div><details><summary aria-labelledby="datei-table-toc-r{r}-c1"></summary>{children}</details></div>"#
    )
}

#[test]
fn on_a_unit_before_the_first_entry_every_branch_renders_closed() {
    let html = gaps("true").render(0);
    let t = table(&html);
    let expected = format!(
        r#"<div class="datei-table datei-table-toc">{}{LOOSE}{}</div>"#,
        branch(0, "h1", &(row("sec", "s1") + &row("sec", "s2"))),
        branch(4, "h3", &row("sec", "s4")),
    );
    let expected = with_token(t, &expected);
    assert!(t.starts_with(&expected), "{t}\n{expected}");
}

#[test]
fn a_flat_table_marks_only_rows_on_the_displayed_unit_current() {
    let f = fixture_full(GAPS, &[("head", "head", None, "true"), ("sec", "hi", None, "true")], 1);
    let gap = f.render(2);
    let t = table(&gap);
    let expected = format!(
        r#"<div class="datei-table datei-table-toc">{}{}{}{LOOSE}{}{}</div>"#,
        row("head", "h1"),
        row("sec", "s1"),
        row("sec", "s2"),
        row("head", "h3"),
        row("sec", "s4"),
    );
    let expected = with_token(t, &expected);
    assert!(t.starts_with(&expected), "{t}\n{expected}");
    let on_unit = f.render(3);
    let t = table(&on_unit);
    assert_eq!(link_of(t, "h3"), current_link(t, "h3", "page"), "{t}");
}

impl Fixture {
    /// The table painted for the panel at `position`, the request holding
    /// `query`; a group's toggle is `/u?key=<key>&open=<state>`.
    fn render_in_panel(&mut self, position: usize, query: &[(&str, &str)]) -> String {
        use datei_web::ir::search_strings::TextFolder;
        use datei_web::viewer::carried_query::CarriedQuery;
        use datei_web::viewer::dt_printer::{render_panel_table_cell, DtRenderCtx, PanelGroups, RequestParams};
        use datei_web::viewer::toc_filter::TocFilter;
        let query: std::collections::HashMap<String, String> =
            query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| {
                let table = dt_tables::resolve_table_by_name(tx.conn(), view, Some("toc"))?.expect("table");
                let carried = CarriedQuery::for_view(&datei_web::ReadHandle::new(tx.conn()), view, &query)?;
                let root =
                    datei_store_build::ir::route::list_route_map_ordered(tx.conn(), view)?[position].root_node_id;
                let mut emitted = std::collections::HashSet::new();
                let mut ctx = DtRenderCtx {
                    view_id: view,
                    chunk_root: Some(root),
                    params: RequestParams::from_query_map(&query),
                    realisation: &datei_store_build::processing::substitution::RealisationRender::default(),
                    emitted_ids: &mut emitted,
                    marks: None,
                    links: None,
                    references: None,
                    position,
                    carried_suffix: "",
                };
                let href = |key: &str, open: bool| format!("/u?key={key}&open={open}");
                let profile = datei_web::ir::IrDb::get_search_profile_in_conn(tx.conn())?;
                let filter = TocFilter::new(TextFolder::new(&profile), carried.groups().filter());
                let groups = PanelGroups::new(carried.groups(), &href, "Entries of", filter.as_ref());
                render_panel_table_cell(&datei_web::ReadHandle::new(tx.conn()), table, &mut ctx, &groups)
            })
            .expect("paint")
    }
}

#[test]
fn in_the_panel_a_branch_opens_by_a_link_and_paints_its_children_only_open() {
    let mut f = gaps("true");
    let plain = f.render(0);
    let key = href_of(&plain, "h1")["?at=".len()..].to_string();
    let h3 = href_of(&plain, "h3")["?at=".len()..].to_string();

    let closed = f.render_in_panel(0, &[]);
    let t = table(&closed);
    assert_eq!(t.matches(r#"aria-expanded="false""#).count(), 2, "{t}");
    assert!(!t.contains(">s1</a>") && !t.contains("<details"), "{t}");
    assert!(
        t.contains(&format!(
            r#"href="/u?key={key}&amp;open=true#datei-table-toc-r0" aria-expanded="false" aria-label="Entries of" aria-labelledby="datei-table-toc-r0-t datei-table-toc-r0-c1""#
        )),
        "{t}"
    );

    let opened = f.render_in_panel(0, &[("toc-open", &key)]);
    let t = table(&opened);
    assert!(t.contains(">s1</a>") && t.contains(">s2</a>"), "{t}");
    assert!(!t.contains(">s4</a>"), "only the group the reader opened: {t}");
    assert!(
        t.contains(&format!("href=\"/u?key={key}&amp;open=false#")),
        "an open group's toggle closes it: {t}"
    );
    assert!(t.contains(&format!("href=\"/u?key={h3}&amp;open=true#")), "{t}");
    assert_eq!(t.matches("</div>").count(), t.matches("<div").count(), "{t}");
}

#[test]
fn in_the_panel_the_group_holding_the_current_entry_is_open_and_closes_by_its_toggle() {
    let mut f = gaps("true");
    let key = href_of(&f.render(0), "h1")["?at=".len()..].to_string();
    // Unit 1 holds h1, s1 and s2.
    let html = f.render_in_panel(1, &[]);
    let t = table(&html);
    assert!(t.contains(">s1</a>") && t.contains(">s2</a>"), "{t}");
    // Every branch has a toggle; h1's is open.
    assert_eq!(t.matches("datei-table-toggle").count(), 2, "{t}");
    assert_eq!(t.matches(r#"aria-expanded="false""#).count(), 1, "{t}");
    assert!(t.contains(&format!("href=\"/u?key={key}&amp;open=false#")), "{t}");

    let closed = f.render_in_panel(1, &[("toc-closed", &key)]);
    let t = table(&closed);
    assert!(!t.contains(">s1</a>"), "a closed group paints no children: {t}");
    assert_eq!(t.matches(r#"aria-expanded="false""#).count(), 2, "{t}");
}

impl Fixture {
    /// Gives the view's panel a fast filter.
    fn with_panel_filter(mut self) -> Self {
        let view = self.view;
        self.db
            .with_lifecycle_tx(|tx| {
                view_config::set::<String>(tx, view, &ViewConfigKey::PanelFilterLabel, &"Filter".into())
            })
            .unwrap();
        self
    }
}

/// The texts of the links the table paints, in order, without the groups'
/// toggles.
fn shown(html: &str) -> Vec<String> {
    link_texts(html).into_iter().filter(|text| !text.is_empty()).collect()
}

#[test]
fn in_the_panel_a_term_keeps_the_matching_rows_and_opens_the_group_holding_one() {
    let mut f = gaps("true").with_panel_filter();
    let key = href_of(&f.render(0), "h1")["?at=".len()..].to_string();
    // The reader closed h1; it holds the match, so it opens.
    let html = f.render_in_panel(0, &[("toc-q", "s2"), ("toc-closed", &key)]);
    let t = table(&html);
    assert_eq!(shown(t), ["h1", "s2"], "{t}");
    assert!(t.contains(r#"aria-expanded="true""#), "{t}");
    assert_eq!(t.matches("</div>").count(), t.matches("<div").count(), "{t}");
}

#[test]
fn in_the_panel_a_matching_group_shows_all_its_rows() {
    let mut f = gaps("true").with_panel_filter();
    let t = f.render_in_panel(0, &[("toc-q", "H3")]);
    assert_eq!(shown(table(&t)), ["h3", "s4"], "{t}");
}

#[test]
fn in_the_panel_a_term_is_a_prefix_of_a_word_and_finds_nothing_else() {
    let mut f = gaps("true").with_panel_filter();
    let t = f.render_in_panel(0, &[("toc-q", "s")]);
    assert_eq!(shown(table(&t)), ["h1", "s1", "s2", "h3", "s4"], "{t}");
    let t = f.render_in_panel(0, &[("toc-q", "1")]);
    assert_eq!(
        shown(table(&t)),
        Vec::<String>::new(),
        "a term inside a word finds nothing: {t}"
    );
}

#[test]
fn without_a_fast_filter_the_term_is_ignored() {
    let mut f = gaps("true");
    let t = f.render_in_panel(0, &[("toc-q", "s2")]);
    let t = table(&t);
    assert_eq!(shown(t), ["h1", "h3"], "{t}");
    assert_eq!(t.matches(r#"aria-expanded="false""#).count(), 2, "{t}");
}
