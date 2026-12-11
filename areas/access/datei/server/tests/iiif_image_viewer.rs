//! A view's image pane as `render_image_viewers_for_chunk` renders it for a
//! unit: the images the unit's ranges overlap in `<image-viewer>`, its
//! options, its id and label, and its no-JavaScript fallback.

use datei_core_testing::ProjectBuilder;
use datei_server_testing::{build_model, publish_all, Names};
use datei_store_build::files::{FileRole, LogicalPath, ProjectFiles};
use datei_store_build::ir::config_doc::{export_config, ConfigDoc, ConfigEntryDoc, CONFIG_FORMAT_VERSION};
use datei_store_build::ir::image_viewer::ViewerOptions;
use datei_store_build::ir::types::ViewerInitial;
use datei_store_build::ir::view_config::ViewConfigKey;
use datei_store_build::ir::SCHEMA_VERSION;
use datei_web::viewer::iiif_image_viewer::render_image_viewers_for_chunk;
use datei_web::viewer::RequestParams;
use scraper::{ElementRef, Html, Selector};
use tempfile::TempDir;

use crate::support::{get, router_over};

const HEADER: &str = "<teiHeader><fileDesc><titleStmt><title>T</title></titleStmt><publicationStmt><p>P</p></publicationStmt><sourceDesc><p>S</p></sourceDesc></fileDesc></teiHeader>";

/// Two manuscript pages; the second `div` begins on the first page and
/// holds a photograph.
const A: &str = r#"<pb xml:id="a1"/><div><p xml:id="ap1">one</p></div><div><p xml:id="ap2">two</p><figure facs="ph1"><p>fig</p></figure></div><pb xml:id="a2"/><div><p xml:id="ap3">three</p></div>"#;

/// A page, and an unlabelled graphic with a permalink.
const B: &str = r#"<pb xml:id="b1"/><div><p>bee</p><graphic url="g1"/></div>"#;

/// No anchor at all.
const C: &str = r#"<div><p>sea</p></div>"#;

const DRIVING: &str = r##"<TEI xmlns="http://www.tei-c.org/ns/1.0"><teiHeader><fileDesc><titleStmt><title>D</title></titleStmt><sourceDesc><listWit><witness xml:id="w1"><abbr>W1</abbr></witness></listWit></sourceDesc></fileDesc></teiHeader><text><body><p>n/a</p></body></text><standOff><linkGrp type="alignment" xml:id="W.1" n="One" domains="#w1"><link xml:id="W.1.1" target="a.xml#ap1"/></linkGrp><linkGrp type="alignment" xml:id="W.2" n="Two" domains="#w1"><link xml:id="W.2.1" target="a.xml#ap3"/></linkGrp></standOff></TEI>"##;

/// Pages from a IIIF 3 source through a labelled table, photographs from a
/// IIIF 2 source, graphics from an archive with permalinks.
const MAP: &str = r#"[[source]]
name = "library"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.invalid/v3/{value}"
table = "images/pages.csv"

[[source]]
name = "photos"
kind = "iiif_image"
iiif_version = 2
template = "https://iiif.invalid/v2/{key}"

[[source]]
name = "archive"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.invalid/archive/{key}"
permalink = "https://iiif.invalid/item/{key}"

[[rule]]
name = "graphics"
selector = "tei-graphic"
key = [{ attribute = "url" }]
source = "archive"
role = "graphic"

[[rule]]
name = "pages"
selector = "tei-pb"
key = [{ xml_id = true }]
source = "library"
role = "facsimile"

[[rule]]
name = "figures"
selector = "tei-figure"
key = [{ attribute = "facs" }]
source = "photos"
role = "photo"
label = "Photo"
"#;

const TABLE: &str = "key,value,label\na1,a-1,Folio 1r\na2,a-2,Folio 1v\nb1,b-1,\"Leaf <b> & \"\"c\"\"\"\n";

/// `main` chunks `a.xml` by `div`; `whole` reads `b.xml` then `a.xml` as
/// one unit; `plain` reads `c.xml`; `driven` pages two windows over `a.xml`.
fn config() -> String {
    format!(
        r#"
[meta]
schema_version = {SCHEMA_VERSION}
config_format_version = {CONFIG_FORMAT_VERSION}
project_id = "images"

[project]
publisher_levels = false

[project.pointer_config]
mode = "positive_list"
attributes = ["target"]

[project.whitespace_config]
honour_xml_space = true

[[project.image_maps]]
name = "images"
path = "images/map.toml"

[[views]]
name = "main"
label = "Main"

[[views.config]]
key = "view.chunking"
value = "container"

[[views.config]]
key = "container.element"
value = "div"

[[views.files]]
original_path = "a.xml"
kind = "tei"
sort_index = 0

[[views]]
name = "whole"
label = "Whole"

[[views.config]]
key = "view.chunking"
value = "none"

[[views.files]]
original_path = "b.xml"
kind = "tei"
sort_index = 0

[[views.files]]
original_path = "a.xml"
kind = "tei"
sort_index = 1

[[views]]
name = "plain"
label = "Plain"

[[views.files]]
original_path = "c.xml"
kind = "tei"
sort_index = 0

[[views]]
name = "driven"
label = "Driven"
driving_file = "driving.xml"

[[views.config]]
key = "view.display_unit_kind"
value = "file_driven"
"#
    )
}

pub(crate) fn files() -> ProjectFiles {
    let mut project = ProjectBuilder::new();
    let tei = |body: &str| {
        format!(r#"<TEI xmlns="http://www.tei-c.org/ns/1.0">{HEADER}<text><body>{body}</body></text></TEI>"#)
    };
    for (path, role, text) in [
        ("a.xml", FileRole::Edition, tei(A)),
        ("b.xml", FileRole::Edition, tei(B)),
        ("c.xml", FileRole::Edition, tei(C)),
        ("driving.xml", FileRole::DrivingFile, DRIVING.to_string()),
        ("images/map.toml", FileRole::ImageMap, MAP.to_string()),
        ("images/pages.csv", FileRole::ImageTable, TABLE.to_string()),
    ] {
        project
            .insert(LogicalPath::new(path).unwrap(), role, text.into_bytes())
            .expect("a layout entry");
    }
    project.configuration(config());
    ProjectFiles::open(project.into_source()).expect("the project opens")
}

/// The project's configuration as a build exports it, every view
/// published, with each view's seeded page setup spelled out.
pub(crate) fn exported() -> ConfigDoc {
    let scratch = TempDir::new().unwrap();
    let doc = publish_all(ConfigDoc::parse(&config()).expect("the configuration parses"));
    let path = build_model(scratch.path(), "0001", &files(), &doc);
    let conn = rusqlite::Connection::open(path).expect("open");
    export_config(&conn, "images").expect("export")
}

/// The viewer `facsimile` of `view`, its image pane.
pub(crate) struct ViewViewer {
    pub(crate) view: &'static str,
    pub(crate) roles: Option<Vec<String>>,
    initial: ViewerInitial,
    options: Option<ViewerOptions>,
}

impl ViewViewer {
    pub(crate) fn on(view: &'static str) -> Self {
        Self {
            view,
            roles: None,
            initial: ViewerInitial::First,
            options: None,
        }
    }

    pub(crate) fn add_to(self, doc: &mut ConfigDoc) {
        let view = doc.views.iter_mut().find(|v| v.name == self.view).expect("the view");
        let viewer = serde_json::json!({
            "name": "facsimile",
            "place": "pane",
            "label": "Facsimile",
            "roles": self.roles,
            "initial": self.initial,
            "options": self.options,
        });
        let mut viewer = viewer.as_object().expect("an object").clone();
        viewer.retain(|_, value| !value.is_null());
        view.config.push(ConfigEntryDoc {
            key: ViewConfigKey::ViewImageViewers.to_dotted(),
            value: serde_json::Value::Array(vec![viewer.into()]).to_string(),
        });
    }
}

/// The project built under `doc` as project 0001.
pub(crate) fn build(doc: &ConfigDoc) -> TempDir {
    let dir = TempDir::new().unwrap();
    build_model(dir.path(), "0001", &files(), doc);
    dir
}

/// The HTML the server answers for `uri` of the project built in `dir`.
pub(crate) async fn page(dir: TempDir, uri: &str) -> String {
    let (_dir, router) = router_over(dir, &[], Names::default()).await;
    let (status, _, body) = get(&router, uri).await;
    assert_eq!(status, 200, "{uri}");
    String::from_utf8(body).unwrap()
}

/// The view's viewer as rendered for unit `n` of the view, the project
/// configured by `doc` with `viewer` added.
fn markup(doc: ConfigDoc, viewer: ViewViewer, n: usize) -> String {
    markup_where(doc, viewer, n, |_| Vec::new())
}

/// [`markup`] for the request whose query `prepare` gives, after it wrote
/// the read model.
fn markup_where(
    mut doc: ConfigDoc,
    viewer: ViewViewer,
    n: usize,
    prepare: impl FnOnce(&rusqlite::Connection) -> Vec<(String, String)>,
) -> String {
    let view = viewer.view;
    viewer.add_to(&mut doc);
    let dir = TempDir::new().unwrap();
    let path = build_model(dir.path(), "0001", &files(), &doc);
    let conn = rusqlite::Connection::open(path).expect("open");
    let query = prepare(&conn).into_iter().collect();
    let view = datei_store_build::ir::db::find_view_id_by_name_in_conn(&conn, view)
        .expect("read")
        .expect("the view");
    let handle = datei_web::ReadHandle::new(&conn);
    let params = RequestParams::from_query_map(&query);
    let viewers = render_image_viewers_for_chunk(&handle, view, n, &params, false, None).expect("render");
    viewers.pane.expect("the pane").html
}

/// [`markup`], parsed.
fn rendered_in(doc: ConfigDoc, viewer: ViewViewer, n: usize) -> Html {
    Html::parse_fragment(&markup(doc, viewer, n))
}

/// [`rendered_in`] the exported project.
fn rendered(viewer: ViewViewer, n: usize) -> Html {
    rendered_in(exported(), viewer, n)
}

pub(crate) fn select<'a>(html: &'a Html, selector: &str) -> Vec<ElementRef<'a>> {
    html.select(&Selector::parse(selector).unwrap()).collect()
}

/// The screen's one viewer.
fn viewer(html: &Html) -> ElementRef<'_> {
    let viewers = select(html, "image-viewer");
    assert_eq!(viewers.len(), 1, "{}", html.html());
    viewers[0]
}

fn json(element: ElementRef<'_>, attribute: &str) -> serde_json::Value {
    serde_json::from_str(element.value().attr(attribute).expect(attribute)).expect("JSON")
}

/// The keys of the viewer's images: each tile source's last path segment
/// but one (`…/{key}/info.json`).
fn shown(element: ElementRef<'_>) -> Vec<String> {
    json(element, "tile-sources")
        .as_array()
        .expect("a list")
        .iter()
        .map(|s| {
            s.as_str()
                .unwrap()
                .trim_end_matches("/info.json")
                .rsplit('/')
                .next()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[test]
fn test_first_shows_the_image_that_began_before_the_unit() {
    let html = rendered(ViewViewer::on("main"), 1);
    let viewer = viewer(&html);
    assert_eq!(shown(viewer), ["a-1", "ph1"]);
    assert_eq!(viewer.value().attr("id"), Some("datei-iiif-image-viewer-facsimile"));
    assert_eq!(viewer.value().attr("label"), Some("Facsimile"));
}

#[test]
fn test_viewer_roles_keep_only_their_images() {
    let pane = ViewViewer {
        roles: Some(vec!["facsimile".into()]),
        ..ViewViewer::on("main")
    };
    let html = rendered(pane, 1);
    assert_eq!(shown(viewer(&html)), ["a-1"]);
}

#[test]
fn test_initial_none_opens_empty_and_links_every_image() {
    let pane = ViewViewer { initial: ViewerInitial::Empty, ..ViewViewer::on("main") };
    let html = rendered(pane, 1);
    let viewer = viewer(&html);
    assert_eq!(viewer.value().attr("tile-sources"), Some("[]"));
    assert!(select(&html, "image-viewer img").is_empty(), "no thumbnail");
    let links: Vec<String> = select(&html, "image-viewer .datei-iiif-image-links a")
        .iter()
        .map(|a| a.text().collect())
        .collect();
    assert_eq!(links, ["Folio 1r", "Photo"]);
}

#[test]
fn test_unit_without_images_renders_an_empty_viewer_without_fallback() {
    let html = rendered(ViewViewer::on("plain"), 0);
    let viewer = viewer(&html);
    assert_eq!(viewer.value().attr("tile-sources"), Some("[]"));
    assert_eq!(viewer.inner_html(), "");
}

#[test]
fn test_view_over_two_files_orders_images_by_sort_index() {
    let html = rendered(ViewViewer::on("whole"), 0);
    assert_eq!(shown(viewer(&html)), ["b-1", "g1", "a-1", "ph1", "a-2"]);
}

#[test]
fn test_driven_window_shows_the_images_of_its_cells() {
    let first = rendered(ViewViewer::on("driven"), 0);
    assert_eq!(shown(viewer(&first)), ["a-1"]);
    let second = rendered(ViewViewer::on("driven"), 1);
    assert_eq!(shown(viewer(&second)), ["a-2"]);
}

#[test]
fn test_fallback_is_a_thumbnail_of_the_initial_image_then_links() {
    let html = markup(exported(), ViewViewer::on("main"), 1);
    let fallback = concat!(
        r#"<div class="datei-iiif-image-fallback">"#,
        r#"<a href="https://iiif.invalid/v3/a-1/full/max/0/default.jpg">"#,
        r#"<img src="https://iiif.invalid/v3/a-1/full/,240/0/default.jpg" width="240" height="240" alt="Folio 1r" style="object-fit: contain" loading="lazy" decoding="async" referrerpolicy="no-referrer">"#,
        r#"</a>"#,
        r#"<ul class="datei-iiif-image-links"><li><a href="https://iiif.invalid/v2/ph1/full/full/0/default.jpg">Photo</a></li></ul>"#,
        r#"</div></image-viewer>"#,
    );
    assert!(html.contains(fallback), "{html}");
}

#[test]
fn test_labels_are_shown_and_escaped() {
    let html = rendered(ViewViewer::on("whole"), 0);
    assert!(!html.html().contains("<b>"), "a label is never markup");
    let viewer = viewer(&html);
    let meta = json(viewer, "source-meta");
    let labels: Vec<Option<&str>> = meta.as_array().expect("a list").iter().map(|m| m["label"].as_str()).collect();
    assert_eq!(
        labels,
        [
            Some(r#"Leaf <b> & "c""#),
            Some("Image 1"),
            Some("Folio 1r"),
            Some("Photo"),
            Some("Folio 1v")
        ]
    );
    let alt = select(&html, "image-viewer img")[0].value().attr("alt");
    assert_eq!(alt, Some(r#"Leaf <b> & "c""#));
}

#[test]
fn test_full_image_urls_follow_each_sources_iiif_version() {
    let html = rendered(ViewViewer::on("main"), 1);
    let hrefs: Vec<String> = json(viewer(&html), "source-meta")
        .as_array()
        .expect("a list")
        .iter()
        .map(|m| m["href"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        hrefs,
        [
            "https://iiif.invalid/v3/a-1/full/max/0/default.jpg",
            "https://iiif.invalid/v2/ph1/full/full/0/default.jpg",
        ]
    );
}

#[test]
fn test_options_merge_the_viewers_over_the_projects() {
    let mut doc = exported();
    doc.project.image_viewer = Some(toml::from_str("navigator = true\nmax_zoom_pixel_ratio = 2.0").unwrap());
    let pane = ViewViewer {
        options: Some(ViewerOptions { max_zoom_pixel_ratio: Some(3.0), ..ViewerOptions::default() }),
        ..ViewViewer::on("main")
    };
    let html = rendered_in(doc, pane, 0);
    assert_eq!(
        json(viewer(&html), "options"),
        serde_json::json!({ "max_zoom_pixel_ratio": 3.0, "navigator": true })
    );
}

#[test]
fn test_unlabelled_image_is_named_by_its_number_and_links_its_permalink() {
    let html = rendered(ViewViewer::on("whole"), 0);
    let first = select(&html, "image-viewer .datei-iiif-image-links a")[0];
    assert_eq!(first.text().collect::<String>(), "Image 1");
    assert_eq!(first.value().attr("href"), Some("https://iiif.invalid/item/g1"));
    assert_eq!(json(viewer(&html), "source-meta")[1]["href"], "https://iiif.invalid/item/g1");
}

#[test]
fn test_the_viewer_is_given_only_https_images() {
    // The photo on the unit, and the second leaf, which the route selects,
    // are stored with an `http` service.
    let html = Html::parse_fragment(&markup_where(exported(), ViewViewer::on("main"), 1, |conn| {
        conn.execute(
            "UPDATE image SET service_url = replace(service_url, 'https:', 'http:') WHERE key IN ('ph1', 'a2')",
            [],
        )
        .expect("tamper");
        let key: String = conn
            .query_row("SELECT route_key FROM image WHERE key = 'a2'", [], |r| r.get(0))
            .expect("the leaf's route key");
        vec![("image".into(), key), ("viewer".into(), "facsimile".into())]
    }));
    let viewer = viewer(&html);
    assert_eq!(shown(viewer), ["a-1"]);
    let links: Vec<String> = select(&html, "image-viewer a")
        .iter()
        .map(|a| a.value().attr("href").unwrap().to_string())
        .collect();
    assert_eq!(links, ["https://iiif.invalid/v3/a-1/full/max/0/default.jpg"]);
}
