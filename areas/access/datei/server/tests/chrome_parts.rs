//! The chrome's parts: the header, the main menu and the panel TOC name
//! their elements with `data-datei-part`, each with the state attributes
//! its part declares, and only with names of the chrome contract.

use std::collections::{BTreeMap, BTreeSet};

use datei_store_build::chrome_contract::Part;
use datei_store_build::ir::toc::TocRole;
use scraper::{Html, Selector};

use crate::{presenter_search_page, toc_landing};

/// Every part a page's elements name, with the attributes of every
/// element naming it.
fn parts_of(html: &str) -> BTreeMap<String, Vec<BTreeSet<String>>> {
    let doc = Html::parse_document(html);
    let named = Selector::parse("[data-datei-part]").unwrap();
    let mut parts: BTreeMap<String, Vec<BTreeSet<String>>> = BTreeMap::new();
    for element in doc.select(&named) {
        let attributes: BTreeSet<String> = element.value().attrs().map(|(name, _)| name.to_string()).collect();
        for name in element.value().attr("data-datei-part").unwrap().split(' ') {
            parts.entry(name.to_string()).or_default().push(attributes.clone());
        }
    }
    parts
}

/// A landing TOC with a branch over a leaf and a line; a panel TOC with a
/// closed branch, an open grid branch holding the view on screen, and a
/// line.
fn toc_fixture() -> toc_landing::Fixture {
    let landing = toc_landing::wrapped(
        r#"<item><list><head>Werke</head><item corresp="VIEW0"/><item><ref target="VIEW1">Materialien</ref> und mehr</item></list></item>"#,
    );
    let panel = toc_landing::wrapped(concat!(
        r#"<item><list><head>Anderes</head><item corresp="VIEW0"/></list></item>"#,
        r#"<item><list rend="grid"><head>Bände</head><item corresp="VIEW1">1</item><item corresp="VIEW0">2</item></list></item>"#,
        r#"<item><ref target="VIEW0">Werk</ref> -- <ref target="VIEW1">Materialien</ref></item>"#,
    ));
    toc_landing::seed(&[
        ("Inhalt", TocRole::Landing, &landing),
        ("Panel", TocRole::Panel, &panel),
    ])
}

/// The parts of the fixtures' pages: the TOC fixture's project page and a
/// reading page beside its panel; a reading page with a view-scoped search,
/// and the search page, its header link current.
async fn rendered_parts() -> BTreeMap<String, Vec<BTreeSet<String>>> {
    let toc = toc_fixture();
    let (_, menu) = toc_landing::get(&toc, "/0002").await;
    let (_, panel) = toc_landing::get(&toc, &format!("/0002/{}", toc.slugs[1])).await;
    let assets = presenter_search_page::scoped();
    let state = presenter_search_page::state(&assets).await;
    let letters = presenter_search_page::first_view(&assets).await;
    let reading = presenter_search_page::page(&state, &format!("/0001/{letters}")).await;
    let search = presenter_search_page::page(&state, "/0001/search").await;
    let mut parts = parts_of(&menu);
    for (name, elements) in [&panel, &reading, &search].into_iter().flat_map(|p| parts_of(p)) {
        parts.entry(name).or_default().extend(elements);
    }
    parts
}

#[tokio::test]
async fn the_header_menu_and_panel_toc_carry_every_part_with_its_states() {
    let parts = rendered_parts().await;
    // The header shows a logo only for a theme with one.
    for part in Part::ALL.iter().filter(|p| **p != Part::HeaderLogo) {
        let elements = parts
            .get(part.name())
            .unwrap_or_else(|| panic!("no element names {}: {parts:#?}", part.name()));
        for state in part.states() {
            assert!(
                elements.iter().any(|a| a.contains(state.attribute())),
                "no {} element carries {}",
                part.name(),
                state.attribute()
            );
        }
    }
}

#[tokio::test]
async fn every_part_a_page_names_is_a_contract_part() {
    let contract: BTreeSet<&str> = Part::ALL.iter().map(|p| p.name()).collect();
    for name in rendered_parts().await.keys() {
        assert!(contract.contains(name.as_str()), "{name} is no contract part");
    }
}

#[tokio::test]
async fn a_project_without_a_landing_toc_lists_its_views_under_the_header_parts() {
    let toc = toc_landing::seed(&[]);
    let (_, html) = toc_landing::get(&toc, "/0002").await;
    let parts = parts_of(&html);
    for part in [Part::Header, Part::HeaderTitle] {
        assert!(parts.contains_key(part.name()), "{}: {html}", part.name());
    }
    assert!(html.contains(r#"class="viewlist""#), "{html}");
}
