//! The reading screen's image viewers: the pane beside the text, the modal
//! viewers and their controls, and the trigger route that selects an image
//! in a viewer. Over the fixture of `iiif_image_viewer`.

use datei_server_testing::{build_model, Names};
use datei_store_build::ir::config_doc::{ConfigDoc, ConfigEntryDoc};
use datei_store_build::ir::view_config::ViewConfigKey;
use scraper::{ElementRef, Html};
use tempfile::TempDir;

use crate::iiif_image_viewer::{exported, files, select};
use crate::support::{get, router_over};

/// `main` with `viewers` (`view.image_viewers` JSON) and a table linking
/// every paragraph's facsimile to the viewer `target`.
fn configured(viewers: &str, target: &str) -> ConfigDoc {
    let mut doc = exported();
    let view = doc.views.iter_mut().find(|v| v.name == "main").expect("the view");
    view.config.push(ConfigEntryDoc {
        key: ViewConfigKey::ViewImageViewers.to_dotted(),
        value: viewers.into(),
    });
    let part = crate::iiif_image_triggers::part("link", &format!(r#","roles":["facsimile"],"viewer":"{target}""#));
    crate::iiif_image_triggers::add_table(&mut doc, "main", "p", &part);
    doc
}

const PANE: &str = r#"[{"name":"facsimile","place":"pane","label":"Facsimile"}]"#;
const PANE_AND_MODAL: &str = r#"[{"name":"facsimile","place":"pane","label":"Facsimile"},
    {"name":"zoom","place":"modal","label":"Zoom","roles":["facsimile"]}]"#;

/// A built project: the reading screen it answers, and the route key of
/// an image by its table value or, without a table, its key.
struct Screen {
    dir: TempDir,
    db: std::path::PathBuf,
}

impl Screen {
    fn new(doc: &ConfigDoc) -> Self {
        let dir = TempDir::new().unwrap();
        let db = build_model(dir.path(), "0001", &files(), doc);
        Screen { dir, db }
    }

    fn key(&self, value: &str) -> String {
        rusqlite::Connection::open(&self.db)
            .unwrap()
            .query_row("SELECT route_key FROM image WHERE ?1 IN (value, key)", [value], |r| r.get(0))
            .expect("the image")
    }

    async fn get(self, uri: &str) -> Html {
        let (_dir, router) = router_over(self.dir, &[], Names::default()).await;
        let (status, _, body) = get(&router, uri).await;
        assert_eq!(status, 200, "{uri}");
        let body = String::from_utf8(body).unwrap();
        assert!(!body.contains('\u{5}'), "a trigger's route mark is left unfilled: {body}");
        Html::parse_document(&body)
    }
}

/// The keys of a viewer's tile sources (`…/{key}/info.json`).
fn shown(viewer: ElementRef<'_>) -> Vec<String> {
    let sources: Vec<String> = serde_json::from_str(viewer.value().attr("tile-sources").unwrap()).unwrap();
    sources
        .iter()
        .map(|s| s.trim_end_matches("/info.json").rsplit('/').next().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn test_pane_sits_once_beside_the_text_outside_the_edition() {
    let html = Screen::new(&configured(PANE, "facsimile"))
        .get("/datei/0001/main/chunk/0")
        .await;
    let panes = select(
        &html,
        ".reading-body > .datei-reading-split > .reading-text + aside.datei-image-pane",
    );
    assert_eq!(panes.len(), 1, "{}", html.html());
    let pane = panes[0].value();
    assert_eq!(pane.attr("aria-label"), Some("Facsimile"));
    assert!(pane.attr("data-ignore").is_some());
    let viewer = select(&html, "aside.datei-image-pane > image-viewer")[0];
    assert_eq!(viewer.value().attr("id"), Some("datei-iiif-image-viewer-facsimile"));
    assert_eq!(shown(viewer), ["a-1"]);
    assert_eq!(select(&html, "head script[src$='image-viewer.js']").len(), 1);
}

#[tokio::test]
async fn test_view_without_viewers_keeps_the_text_beside_the_drawer() {
    let html = Screen::new(&exported()).get("/datei/0001/main/chunk/0").await;
    assert_eq!(
        select(&html, ".reading-body > .reading-text > .edition").len(),
        1,
        "{}",
        html.html()
    );
}

#[tokio::test]
async fn test_trigger_route_shows_its_image_in_the_pane() {
    let screen = Screen::new(&configured(PANE, "facsimile"));
    let key = screen.key("a-2");
    let html = screen
        .get(&format!("/datei/0001/main/chunk/0?image={key}&viewer=facsimile"))
        .await;
    let viewer = select(&html, "aside.datei-image-pane > image-viewer")[0];
    // Not one of the unit's images: shown alone, its thumbnail the fallback.
    assert_eq!(shown(viewer), ["a-2"]);
    let thumbnail = select(&html, "aside.datei-image-pane .datei-iiif-image-fallback img")[0];
    assert_eq!(thumbnail.value().attr("alt"), Some("Folio 1v"));
}

#[tokio::test]
async fn test_trigger_route_turns_to_a_listed_image() {
    let screen = Screen::new(&configured(
        r#"[{"name":"facsimile","place":"pane","label":"Facsimile"}]"#,
        "facsimile",
    ));
    let key = screen.key("ph1");
    let html = screen
        .get(&format!("/datei/0001/main/chunk/1?image={key}&viewer=facsimile"))
        .await;
    let viewer = select(&html, "aside.datei-image-pane > image-viewer")[0];
    assert_eq!(shown(viewer), ["a-1", "ph1"]);
    assert_eq!(viewer.value().attr("page"), Some("2"));
}

#[tokio::test]
async fn test_unknown_or_out_of_reach_image_renders_as_without_the_route() {
    let screen = Screen::new(&configured(PANE_AND_MODAL, "facsimile"));
    let photo = screen.key("ph1");
    let (_dir, router) = router_over(screen.dir, &[], Names::default()).await;
    let body = |uri: String| {
        let router = router.clone();
        async move { get(&router, &uri).await.2 }
    };
    let plain = body("/datei/0001/main/chunk/1".into()).await;
    for query in [
        "image=0123456789abcdef&viewer=facsimile".to_string(),
        "image=ZZZ&viewer=facsimile".to_string(),
        format!("image={photo}&viewer=nope"),
        // The modal shows the facsimile role only.
        format!("image={photo}&viewer=zoom"),
    ] {
        assert_eq!(body(format!("/datei/0001/main/chunk/1?{query}")).await, plain, "{query}");
    }
}

#[tokio::test]
async fn test_modal_opens_from_its_button_and_a_route_opens_it_on_load() {
    let screen = Screen::new(&configured(PANE_AND_MODAL, "zoom"));
    let key = screen.key("a-1");
    let dir_doc = configured(PANE_AND_MODAL, "zoom");
    let closed = Screen::new(&dir_doc).get("/datei/0001/main/chunk/0").await;
    let button = select(&closed, ".reading-top button[popovertarget='datei-image-modal-zoom']");
    assert_eq!(button.len(), 1, "{}", closed.html());
    assert_eq!(button[0].text().collect::<String>(), "Zoom");
    let modal = select(&closed, "main.reading > div[popover]#datei-image-modal-zoom")[0].value();
    assert_eq!(modal.attr("role"), Some("dialog"));
    assert_eq!(modal.attr("class"), Some("datei-popover datei-image-modal"));
    assert_eq!(
        select(&closed, "#datei-image-modal-zoom-label")[0].text().collect::<String>(),
        "Zoom"
    );

    let open = screen.get(&format!("/datei/0001/main/chunk/0?image={key}&viewer=zoom")).await;
    let modal = select(&open, "main.reading > div[popover]#datei-image-modal-zoom")[0].value();
    assert_eq!(modal.attr("class"), Some("datei-popover datei-image-modal"));
    assert_eq!(modal.attr("data-init"), Some("el.showPopover()"));
    assert_eq!(modal.attr("data-close-href"), Some("/datei/0001/main/chunk/0"));
    assert_eq!(modal.attr("data-viewer-name"), Some("zoom"));
    assert_eq!(
        select(&open, "#datei-image-modal-zoom-opener[popovertarget='datei-image-modal-zoom']").len(),
        1
    );
    let close = select(&open, "#datei-image-modal-zoom button.datei-popover-close")[0].value();
    assert_eq!(
        (close.attr("popovertarget"), close.attr("popovertargetaction")),
        (Some("datei-image-modal-zoom"), Some("hide"))
    );
    assert_eq!(close.attr("aria-label"), Some("Close"));
    assert_eq!(shown(select(&open, "#datei-image-modal-zoom image-viewer")[0]), ["a-1"]);
}

#[tokio::test]
async fn test_trigger_links_the_route_without_the_hidden_pane() {
    let html = Screen::new(&configured(PANE, "facsimile"))
        .get("/datei/0001/main/chunk/2?pane=off&hide-slot=")
        .await;
    assert!(select(&html, ".datei-image-pane, .datei-reading-split").is_empty());
    let trigger = select(&html, ".datei-iiif-image a[data-iv-target]")[0].value();
    let href = trigger.attr("href").unwrap();
    assert!(
        href.starts_with("/datei/0001/main/chunk/2?image=") && !href.contains("pane"),
        "{href}"
    );
    // The reader's choice rides the unit navigation.
    let prev = select(&html, "a.navlink")[0].value().attr("href").unwrap();
    assert!(prev.ends_with("pane=off"), "{prev}");
    let show = select(&html, "form.pane-toggle button")[0].value();
    assert_eq!((show.attr("aria-pressed"), show.attr("name")), (Some("false"), None));
}

#[tokio::test]
async fn test_pane_toggle_hides_the_pane_and_keeps_the_reading_state() {
    let html = Screen::new(&configured(PANE, "facsimile"))
        .get("/datei/0001/main/chunk/1?elem=p&hi=true")
        .await;
    let form = select(&html, ".reading-top form.pane-toggle")[0];
    assert_eq!(form.value().attr("method"), Some("get"));
    let inputs: Vec<_> = form
        .select(&scraper::Selector::parse("input[type=hidden]").unwrap())
        .map(|i| (i.value().attr("name").unwrap(), i.value().attr("value").unwrap()))
        .collect();
    assert!(
        inputs.contains(&("elem", "p")) && inputs.contains(&("hi", "true")),
        "{inputs:?}"
    );
    let hide = select(&html, "form.pane-toggle button")[0].value();
    assert_eq!(
        (hide.attr("name"), hide.attr("value"), hide.attr("aria-pressed")),
        (Some("pane"), Some("off"), Some("true"))
    );
}

#[test]
fn test_preview_fragment_renders_the_viewers_after_the_grid_with_unit_ids() {
    let screen = Screen::new(&configured(PANE_AND_MODAL, "zoom"));
    let conn = rusqlite::Connection::open(&screen.db).unwrap();
    let view = datei_store_build::ir::db::find_view_id_by_name_in_conn(&conn, "main")
        .unwrap()
        .expect("the view");
    let fragment = datei_web::viewer::render_preview_fragment(
        &datei_web::ReadHandle::new(&conn),
        view,
        1,
        &[],
        &datei_web::viewer::HighlightSpec::default(),
        &datei_web::viewer::RequestParams::default(),
        "images",
    )
    .expect("render");
    let html = Html::parse_fragment(&fragment);
    let pane = select(&html, ".datei-grid ~ aside.datei-image-pane > image-viewer");
    assert_eq!(pane[0].value().attr("id"), Some("datei-iiif-image-viewer-facsimile-1"));
    let button = select(&html, "button.slot-popover[popovertarget='datei-image-modal-zoom-1']");
    assert_eq!(button.len(), 1, "{fragment}");
    let modal = select(&html, "#datei-image-modal-zoom-1")[0].value();
    assert_eq!(modal.attr("class"), Some("datei-popover datei-image-modal"));
    assert!(select(&html, "#datei-image-modal-zoom-1 #datei-iiif-image-viewer-zoom-1").len() == 1);
    // A trigger here targets an id no element has, so it stays a link to its image.
    let trigger = select(&html, ".datei-iiif-image a[data-iv-target]")[0].value();
    assert!(trigger.attr("href").unwrap().starts_with("https://iiif.invalid/"));
}
