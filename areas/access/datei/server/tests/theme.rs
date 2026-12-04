//! A project's theme as its pages and `theme.css` serve it: a theme with a break serves its
//! valid part, a font family outside the bundled catalog loads nothing and is reported, and a
//! project without a theme links no `theme.css` and answers 404 for it.

use datei_server_testing::{build_model, publish_all, Names};
use datei_web::output::bundled_fonts;
use tracing_test::traced_test;

use crate::support::{get, router_over};

/// The fixture as project 0001, with `theme` (a `[project.theme]` table) or none, served at
/// `/datei`; its start page and the answer for `theme.css`.
async fn served(theme: Option<&str>) -> (String, (u16, String)) {
    let dir = tempfile::TempDir::new().unwrap();
    let (files, doc) = datei_store_build_testing::fixture();
    let mut doc = publish_all(doc);
    doc.project.theme = theme.map(|table| toml::from_str(table).unwrap());
    build_model(dir.path(), "0001", &files, &doc);
    let (_dir, router) = router_over(dir, &[], Names::default()).await;
    let (status, _, page) = get(&router, "/datei/0001").await;
    assert_eq!(status, 200);
    let (status, _, css) = get(&router, "/datei/0001/theme.css").await;
    (String::from_utf8(page).unwrap(), (status, String::from_utf8(css).unwrap()))
}

#[tokio::test]
async fn a_theme_with_a_break_serves_its_valid_part() {
    let (page, (status, css)) = served(Some(
        r#"
        [tokens]
        primary = "rgb(1, 2, 3)"
        not-a-token = "rgb(4, 5, 6)"
        font-ui = 7
        "#,
    ))
    .await;
    assert!(page.contains("/datei/0001/theme.css?v="), "the page links the theme");
    assert_eq!(status, 200);
    assert!(css.contains("--datei-primary: #010203;"), "{css}");
    assert!(!css.contains("not-a-token") && !css.contains("rgb(4, 5, 6)"), "{css}");
    assert!(!css.contains("--datei-font-ui"), "{css}");
}

#[tokio::test]
#[traced_test]
async fn a_font_family_outside_the_catalog_loads_nothing_and_is_reported() {
    let (page, (status, _)) = served(Some(r#"fonts = ["Jost", "Nowhere Grotesk"]"#)).await;
    assert_eq!(status, 200);
    let jost = bundled_fonts::stylesheet_href("Jost", "/datei/_static").expect("Jost is bundled");
    assert!(page.contains(&jost), "the catalogued family is linked");
    assert!(!page.contains("Nowhere"), "the family outside the catalog is not");
    assert!(logs_contain("Nowhere Grotesk"), "the family outside the catalog is reported");
}

#[tokio::test]
async fn a_project_without_a_theme_links_no_theme_css_and_answers_404_for_it() {
    let (page, (status, _)) = served(None).await;
    assert!(!page.contains("theme.css"), "no theme is linked");
    assert_eq!(status, 404);
}
