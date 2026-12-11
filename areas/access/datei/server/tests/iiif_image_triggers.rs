//! Thumbnails and links of the images governing an element, in a table cell
//! and a band: one `<a href>` per image, named by its label, and the
//! trigger protocol of the view's viewer when that viewer shows its role.
//! Over the fixture of `iiif_image_viewer`.

use datei_store_build::ir::config_doc::{ConfigDoc, DtFilesDoc, DtTableDoc, ItemDoc, SlotDoc};
use datei_store_build::ir::driven_grid::DrivenBandDef;
use datei_store_build::ir::dt_tables::{DtCellDef, DtRowDef};
use scraper::{ElementRef, Html};

use crate::iiif_image_viewer::{build, exported, page, select, ViewViewer};

/// An `iiif_image` value part as cell JSON; `extra` holds further fields.
pub(crate) fn part(display: &str, extra: &str) -> String {
    format!(r#"[{{"type":"iiif_image","display":"{display}"{extra}}}]"#)
}

fn cell(value: &str) -> DtCellDef {
    DtCellDef {
        condition: "true".into(),
        value_json: Some(value.into()),
        style_json: None,
    }
}

/// A slot `name` of `kind` on a grid row of its own of `view`.
fn add_slot(view: &mut datei_store_build::ir::config_doc::ViewDoc, name: &str, kind: &str, dt_table: Option<&str>) {
    let setup = view.page_setup.as_mut().expect("a page setup");
    setup.slots.push(SlotDoc {
        name: name.into(),
        kind: kind.into(),
        dt_table: dt_table.map(Into::into),
        ignore_chunk_boundaries: false,
        dom_equivalent: false,
        keep_only_targets_of_chunk_refs: false,
        keep_only_sources_linking_to_chunk: false,
        unreached_entries: Default::default(),
        picker_element: String::new(),
        picker_attributes_json: None,
    });
    let row = setup.items.iter().map(|i| i.row_index + i.row_span).max().unwrap_or(0);
    let item = ItemDoc {
        row_index: row,
        slot_name: Some(name.into()),
        ..setup.items[0].clone()
    };
    setup.items.push(item);
}

/// A table of `view` with one row per `element` of its files, its one
/// cell painting `value`, on a grid row of its own.
pub(crate) fn add_table(doc: &mut ConfigDoc, view: &str, element: &str, value: &str) {
    let view = doc.views.iter_mut().find(|v| v.name == view).expect("the view");
    view.tables.push(DtTableDoc {
        name: "paragraphs".into(),
        containment_path: None,
        files: Some(DtFilesDoc::All { all: true }),
        restrict_to_current_chunk: false,
        condition: "true".into(),
        style_json: None,
        rows: vec![DtRowDef {
            name: "rows".into(),
            picker_element: element.into(),
            filter_json: None,
            condition: "true".into(),
            style_json: None,
            level: None,
            cells: vec![cell(value)],
        }],
    });
    add_slot(view, "paragraphs", "table", Some("paragraphs"));
}

/// Each table row's links, as `(href, visible text, accessible name)`. A
/// link's own text nodes are what it shows; its whole text, the visually
/// hidden label included, is its name, or a thumbnail's `alt` is.
fn rows(html: &Html) -> Vec<Vec<(String, String, String)>> {
    select(html, ".datei-table-row")
        .into_iter()
        .map(|row| {
            row.select(&scraper::Selector::parse("a").unwrap())
                .map(|a| {
                    let shown: String = a
                        .children()
                        .filter_map(|n| n.value().as_text().map(|t| t.to_string()))
                        .collect();
                    let name = a
                        .select(&scraper::Selector::parse("img").unwrap())
                        .next()
                        .and_then(|img| img.value().attr("alt").map(str::to_string))
                        .unwrap_or_else(|| a.text().collect());
                    (a.value().attr("href").unwrap().to_string(), shown, name)
                })
                .collect()
        })
        .collect()
}

fn links(html: &Html) -> Vec<ElementRef<'_>> {
    select(html, ".datei-iiif-image a")
}

#[tokio::test]
async fn test_table_cell_links_every_governing_image_in_order() {
    let mut doc = exported();
    add_table(&mut doc, "main", "p", &part("link", r#","text":"Facsimile""#));
    let html = Html::parse_document(&page(build(&doc), "/datei/0001/main/chunk/0").await);
    let full = |key: &str| format!("https://iiif.invalid/v3/{key}/full/max/0/default.jpg");
    let link = |href: String, label: &str| (href, "Facsimile".to_string(), format!("Facsimile, {label}"));
    assert_eq!(
        rows(&html),
        [
            // The header's two paragraphs: no image governs them.
            vec![],
            vec![],
            vec![link(full("a-1"), "Folio 1r")],
            vec![link(full("a-1"), "Folio 1r")],
            vec![
                link(full("a-1"), "Folio 1r"),
                link("https://iiif.invalid/v2/ph1/full/full/0/default.jpg".into(), "Photo"),
            ],
            vec![link(full("a-2"), "Folio 1v")],
        ],
        "{}",
        html.html()
    );
}

#[tokio::test]
async fn test_table_cell_thumbnail_is_a_sized_lazy_image() {
    let mut doc = exported();
    add_table(
        &mut doc,
        "main",
        "p",
        &part("thumbnail", r#","height":80,"roles":["facsimile"]"#),
    );
    let html = Html::parse_document(&page(build(&doc), "/datei/0001/main/chunk/0").await);
    let images = select(&html, ".datei-iiif-image a > img");
    assert_eq!(images.len(), 4, "one per paragraph, the photo filtered out: {}", html.html());
    let img = images[0].value();
    assert_eq!(img.attr("src"), Some("https://iiif.invalid/v3/a-1/full/,80/0/default.jpg"));
    assert_eq!((img.attr("width"), img.attr("height")), (Some("80"), Some("80")));
    assert_eq!((img.attr("loading"), img.attr("decoding")), (Some("lazy"), Some("async")));
    assert_eq!(img.attr("referrerpolicy"), Some("no-referrer"));
    assert_eq!(img.attr("alt"), Some("Folio 1r"));
}

#[tokio::test]
async fn test_link_opens_the_permalink_when_the_source_has_one() {
    let mut doc = exported();
    add_table(&mut doc, "whole", "graphic", &part("link", r#","roles":["graphic"]"#));
    let html = Html::parse_document(&page(build(&doc), "/datei/0001/whole/chunk/0").await);
    let hrefs: Vec<_> = links(&html).iter().map(|a| a.value().attr("href").unwrap()).collect();
    assert_eq!(hrefs, ["https://iiif.invalid/item/g1"], "{}", html.html());
    assert_eq!(
        links(&html)[0].text().collect::<String>(),
        "Image 1",
        "an unlabelled image is named by its number"
    );
}

#[tokio::test]
async fn test_a_trigger_and_its_viewer_name_an_unlabelled_image_alike() {
    let mut doc = exported();
    ViewViewer::on("whole").add_to(&mut doc);
    add_table(
        &mut doc,
        "whole",
        "graphic",
        &part("link", r#","roles":["graphic"],"viewer":"facsimile""#),
    );
    let html = Html::parse_document(&page(build(&doc), "/datei/0001/whole/chunk/0").await);
    let trigger = links(&html)[0].value();
    assert_eq!(trigger.attr("data-iv-label"), Some("Image 1"), "{}", html.html());
    let viewer = select(&html, "image-viewer")[0].value();
    let sources: Vec<String> = serde_json::from_str(viewer.attr("tile-sources").unwrap()).unwrap();
    let meta: serde_json::Value = serde_json::from_str(viewer.attr("source-meta").unwrap()).unwrap();
    let at = sources
        .iter()
        .position(|s| Some(s.as_str()) == trigger.attr("data-iv-source"))
        .expect("the viewer lists the trigger's image");
    assert_eq!(meta[at]["label"], "Image 1");
}

#[tokio::test]
async fn test_link_targets_the_views_viewer_of_its_name() {
    let mut doc = exported();
    ViewViewer::on("main").add_to(&mut doc);
    add_table(&mut doc, "main", "p", &part("link", r#","viewer":"facsimile""#));
    let html = Html::parse_document(&page(build(&doc), "/datei/0001/main/chunk/0").await);
    let first = links(&html)[0].value();
    assert_eq!(first.attr("data-iv-target"), Some("datei-iiif-image-viewer-facsimile"));
    assert_eq!(first.attr("data-iv-source"), Some("https://iiif.invalid/v3/a-1/info.json"));
    assert_eq!(first.attr("data-iv-label"), Some("Folio 1r"));
    assert_eq!(
        first.attr("data-iv-href"),
        Some("https://iiif.invalid/v3/a-1/full/max/0/default.jpg")
    );
    // Without JavaScript the trigger is the reading route of this unit
    // naming the image by its route key and the viewer by its name.
    let href = first.attr("href").unwrap();
    let key = href
        .strip_prefix("/datei/0001/main/chunk/0?image=")
        .and_then(|rest| rest.strip_suffix("&viewer=facsimile"))
        .unwrap_or_else(|| panic!("not a trigger route: {href}"));
    assert!(
        key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "{key}"
    );
}

#[tokio::test]
async fn test_link_to_a_role_the_viewer_does_not_show_stays_plain() {
    let mut doc = exported();
    let mut pane = ViewViewer::on("main");
    pane.roles = Some(vec!["photo".into()]);
    pane.add_to(&mut doc);
    add_table(&mut doc, "main", "p", &part("link", r#","viewer":"facsimile""#));
    let html = Html::parse_document(&page(build(&doc), "/datei/0001/main/chunk/0").await);
    let targeted: Vec<String> = links(&html)
        .iter()
        .filter(|a| a.value().attr("data-iv-target").is_some())
        .map(|a| a.value().attr("data-iv-label").unwrap().to_string())
        .collect();
    assert_eq!(targeted, ["Photo"], "{}", html.html());
}

#[tokio::test]
async fn test_band_links_the_images_governing_each_cell() {
    let mut doc = exported();
    let driven = doc.views.iter_mut().find(|v| v.name == "driven").unwrap();
    driven.bands.push(DrivenBandDef {
        name: "images".into(),
        guard: "true".into(),
        default_cell: Some(cell(&part("link", ""))),
        cells: Vec::new(),
    });
    add_slot(driven, "windows", "file_driven", None);
    let first = Html::parse_document(&page(build(&doc), "/datei/0001/driven/chunk/0").await);
    let texts: Vec<String> = links(&first).iter().map(|a| a.text().collect()).collect();
    assert_eq!(texts, ["Folio 1r"], "{}", first.html());
}

#[tokio::test]
async fn test_table_without_image_parts_paints_the_same_with_and_without_images() {
    let table = |doc: &mut ConfigDoc| add_table(doc, "main", "p", r#"[{"type":"durable_id"}]"#);
    let mut with = exported();
    table(&mut with);
    let mut without = with.clone();
    without.project.image_maps.clear();
    let cells = |raw: String| -> Vec<String> {
        let html = Html::parse_document(&raw);
        select(&html, ".datei-table").iter().map(|t| t.html()).collect()
    };
    let with = cells(page(build(&with), "/datei/0001/main/chunk/0").await);
    assert!(!with.is_empty());
    assert_eq!(with, cells(page(build(&without), "/datei/0001/main/chunk/0").await));
}

/// `view` with a text slot over its `<body>`, the viewer `facsimile`, and
/// `elements.{element}.iiif_image` set to `spec` unless it is `None`.
fn text_with_images(view: &'static str, element: &str, spec: Option<&str>) -> ConfigDoc {
    let mut doc = exported();
    ViewViewer::on(view).add_to(&mut doc);
    let main = doc.views.iter_mut().find(|v| v.name == view).unwrap();
    add_slot(main, "text", "text", None);
    let setup = main.page_setup.as_mut().unwrap();
    setup.slots.last_mut().unwrap().picker_element = "body".into();
    if let Some(spec) = spec {
        main.config.push(datei_store_build::ir::config_doc::ConfigEntryDoc {
            key: format!("elements.{element}.iiif_image"),
            value: spec.into(),
        });
    }
    doc
}

#[tokio::test]
async fn test_text_slot_paints_an_elements_images_inside_the_element() {
    let doc = text_with_images("whole", "pb", Some(r#"{"display":"thumbnail","viewer":"facsimile"}"#));
    let html = Html::parse_document(&page(build(&doc), "/datei/0001/whole/chunk/0").await);
    let alts: Vec<_> = select(&html, "tei-pb > .datei-iiif-image > a > img")
        .iter()
        .map(|img| img.value().attr("alt").unwrap().to_string())
        .collect();
    // The slot shows the first file's `<body>`, `b.xml`, whose one page has a labelled image.
    assert_eq!(alts, ["Leaf <b> & \"c\""], "{}", html.html());
    let a = select(&html, "tei-pb > .datei-iiif-image > a")[0].value();
    assert_eq!(a.attr("data-iv-target"), Some("datei-iiif-image-viewer-facsimile"));
    assert_eq!(
        a.attr("data-iv-href"),
        Some("https://iiif.invalid/v3/b-1/full/max/0/default.jpg")
    );
    assert!(
        a.attr("href").unwrap().starts_with("/datei/0001/whole/chunk/0?image="),
        "{:?}",
        a.attr("href")
    );
}

#[tokio::test]
async fn test_text_slot_group_holds_one_link_per_image_with_nothing_between() {
    let doc = text_with_images("main", "figure", Some(r#"{"display":"link","text":"view"}"#));
    let raw = page(build(&doc), "/datei/0001/main/chunk/1").await;
    let html = Html::parse_document(&raw);
    let groups = select(&html, "tei-figure > .datei-iiif-image");
    assert_eq!(groups.len(), 1, "{raw}");
    let inner = groups[0].inner_html();
    assert_eq!(inner.matches("<a ").count(), 2, "the page's image, then the photo: {inner}");
    assert!(inner.contains("</a><a "), "{inner}");
    let names: Vec<_> = select(&html, "tei-figure > .datei-iiif-image > a")
        .iter()
        .map(|a| a.text().collect::<String>())
        .collect();
    assert_eq!(names, ["view, Folio 1r", "view, Photo"]);
}

#[tokio::test]
async fn test_text_slot_text_is_byte_identical_without_the_group() {
    let with = page(
        build(&text_with_images("main", "figure", Some(r#"{"display":"link"}"#))),
        "/datei/0001/main/chunk/1",
    )
    .await;
    let without = page(build(&text_with_images("main", "figure", None)), "/datei/0001/main/chunk/1").await;
    let start = with.find("<span class=\"datei-iiif-image\">").expect("a group");
    let end = start + with[start..].find("</a></span>").expect("its end") + "</a></span>".len();
    assert_eq!(format!("{}{}", &with[..start], &with[end..]), without);
}
