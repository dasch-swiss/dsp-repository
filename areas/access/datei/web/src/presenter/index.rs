//! The index pages: `/{project}/index/{slug}` lists an index's entities,
//! `/{project}/index/{slug}/{id}` one entity with all its occurrences.
//! The contract is in `docs/src/datei/indexes.md`.

use std::collections::HashMap;

use maud::{html, Markup};

use super::project_root::ProjectRoot;
use super::search::results::{paging, resolved_notice};
use super::{edition_header, page_shell, Edition, Here, PageHeading};
use crate::ir::indexes::{IndexEntity, Initial, LoadedIndex, PlaceView, Placed};
use crate::ir::registers::Registers;
use crate::ir::search_strings::TextFolder;
use crate::ir::{NodeId, ViewId};
use crate::presenter::search_page::PageLinks;
use crate::presenter::search_url::encode;

/// A project's index pages, loaded once when the presenter starts.
pub struct ProjectIndexes {
    pub indexes: Vec<LoadedIndex>,
    pub registers: Registers,
    pub folder: TextFolder,
    /// The published views, in document order, as occurrences are placed in
    /// them.
    pub views: Vec<PlaceView>,
    /// Per published view naming an index in `occurrences.index`: the
    /// index's position in `indexes`, and its units' roots in display
    /// order.
    pub unit_roots: HashMap<ViewId, (usize, Vec<NodeId>)>,
}

/// A loaded index by name and slug, as the edition header resolves it.
#[derive(Debug, Clone)]
pub struct IndexLink {
    pub name: String,
    pub slug: String,
}

/// What an entity shows on a page: its link into the register's view, and
/// its placed occurrences (on an index page, one more than shown).
pub struct Shown {
    pub link: Option<Placed>,
    pub occurrences: Vec<Placed>,
}

/// The page asked for, among the pages of `total` items by `size`: its
/// number (the last past the last, the first when not a number), the
/// count of pages (at least 1), and the page asked for past the last.
pub fn resolve_page(asked: Option<&str>, total: usize, size: usize) -> (usize, usize, Option<u32>) {
    let count = total.div_ceil(size).max(1);
    let asked: u32 = asked.and_then(|p| p.parse().ok()).filter(|&p| p >= 1).unwrap_or(1);
    if asked as usize > count {
        (count, count, Some(asked))
    } else {
        (asked as usize, count, None)
    }
}

/// The `initial` value of `group`.
pub fn query_initial(index: &LoadedIndex, group: Option<usize>) -> Option<&str> {
    group.map(|g| match &index.groups[g] {
        Initial::NonLetter => NON_LETTER,
        Initial::Letter(letter) => letter.as_str(),
    })
}

pub fn index_href(root: &ProjectRoot, slug: &str, initial: Option<&str>, q: &str, page: usize) -> String {
    let mut params = Vec::new();
    if let Some(initial) = initial {
        params.push(format!("initial={}", encode(initial)));
    }
    if !q.is_empty() {
        params.push(format!("q={}", encode(q)));
    }
    if page > 1 {
        params.push(format!("page={page}"));
    }
    let base = root.index(slug);
    match params.is_empty() {
        true => base,
        false => format!("{base}?{}", params.join("&")),
    }
}

/// The landing URL of a placed node: its unit, landing on it.
fn landing_href(root: &ProjectRoot, placed: &Placed) -> String {
    let id = encode(&placed.durable_id);
    format!("{}?at={id}#{id}", root.view(&placed.view))
}

/// What an entity is shown as: its label, else its `xml:id`.
fn entity_text(entity: &IndexEntity) -> &str {
    entity.label.as_deref().unwrap_or(&entity.xml_id)
}

pub fn index_page(
    edition: &Edition<'_>,
    index: &LoadedIndex,
    group: Option<usize>,
    q: &str,
    entities: &[IndexEntity],
    shown: &HashMap<NodeId, Shown>,
    links: &PageLinks,
) -> Markup {
    let root = edition.root;
    let slug = &index.index.slug;
    let name = &index.index.name;
    let heading = html! {
        (name)
    };
    let heading = PageHeading::InHeader(heading);
    let page_body = html! {
        (edition_header(edition, Here::Index(slug), heading, None))
        main.index {
            (resolved_notice(links))
            form.index-name role="search" method="get" action=(index_href(root, slug, None, "", 1)) {
                label for="index-q" { "Name" }
                input #index-q name="q" type="search" value=(q);
                button type="submit" { "Search" }
            }
            @if index.index.initials && !index.groups.is_empty() {
                nav.initials aria-label=(name) {
                    @for i in 0..index.groups.len() {
                        @let value = query_initial(index, Some(i)).unwrap_or_default();
                        a   href=(index_href(root, slug, Some(value), "", 1))
                            aria-current=[(group == Some(i)).then_some("page")]
                        { (value) }
                    }
                }
            }
            ol.entities {
                @for entity in entities {
                    @let entity_shown = &shown[&entity.node];
                    li.entity {
                        @let entity_link = &entity_shown.link;
                        @match entity_link {
                            Some(link) => a.entity-label href=(landing_href(root, link)) {
                                (entity_text(entity))
                            }
                            None => span.entity-label { (entity_text(entity)) }
                        }
                        @if !entity_shown.occurrences.is_empty() {
                            ul.occurrences {
                                @for placed in entity_shown.occurrences.iter().take(OCCURRENCES_SHOWN) {
                                    li {
                                        a href=(landing_href(root, placed)) { (placed.unit_label) }
                                    }
                                }
                            }
                            @if entity_shown.occurrences.len() > OCCURRENCES_SHOWN {
                                a.all-occurrences href=(root.entity(slug, &entity.xml_id)) {
                                    "All occurrences"
                                }
                            }
                        }
                    }
                }
            }
            @if links.count > 1 {
                ({
                    paging(
                        links,
                        name,
                        &format!("Page {} of {}", links.number, links.count),
                    )
                })
            }
        }
    };
    page_shell(root, edition.theme, name, page_body)
}

pub fn entity_page(
    edition: &Edition<'_>,
    index: &LoadedIndex,
    entity: &IndexEntity,
    link: Option<&Placed>,
    occurrences: &[Placed],
    links: &PageLinks,
) -> Markup {
    let root = edition.root;
    let text = entity_text(entity);
    let heading = html! {
        @match link {
            Some(link) => a href=(landing_href(root, link)) { (text) }
            None => (text)
        }
    };
    let heading = PageHeading::InHeader(heading);
    let page_body = html! {
        (edition_header(edition, Here::Index(&index.index.slug), heading, None))
        main.index {
            (resolved_notice(links))
            @if !occurrences.is_empty() {
                ul.occurrences {
                    @for placed in occurrences {
                        li {
                            a href=(landing_href(root, placed)) { (placed.unit_label) }
                        }
                    }
                }
            }
            @if links.count > 1 {
                ({
                    paging(
                        links,
                        text,
                        &format!("Page {} of {}", links.number, links.count),
                    )
                })
            }
        }
    };
    page_shell(root, edition.theme, &format!("{text} – {}", index.index.name), page_body)
}

/// What a unit of a view with `occurrences.index` shows: its root entity's
/// first occurrences (one more than shown, to know there are more).
pub struct UnitOccurrences {
    pub index_name: String,
    pub index_slug: String,
    pub entity_xml_id: String,
    pub occurrences: Vec<Placed>,
}

/// A unit's occurrences section: its first occurrences and, with more,
/// the entity page; nothing for an entity without occurrences.
pub fn unit_occurrences_section(root: &ProjectRoot, unit: &UnitOccurrences) -> Markup {
    html! {
        @if !unit.occurrences.is_empty() {
            section.unit-occurrences aria-label=(unit.index_name) {
                ul.occurrences {
                    @for placed in unit.occurrences.iter().take(OCCURRENCES_SHOWN) {
                        li {
                            a href=(landing_href(root, placed)) { (placed.unit_label) }
                        }
                    }
                }
                @if unit.occurrences.len() > OCCURRENCES_SHOWN {
                    a.all-occurrences href=(root.entity(&unit.index_slug, &unit.entity_xml_id)) {
                        "All occurrences"
                    }
                }
            }
        }
    }
}

/// The occurrences an entity shows on its index page; with more, it links
/// its entity page.
pub const OCCURRENCES_SHOWN: usize = 5;

/// The occurrences per page of an entity page.
pub const OCCURRENCES_PER_PAGE: usize = 50;

impl ProjectIndexes {
    /// The loaded indexes by name and slug, in declared order.
    pub fn links(&self) -> Vec<IndexLink> {
        self.indexes
            .iter()
            .map(|i| IndexLink { name: i.index.name.clone(), slug: i.index.slug.clone() })
            .collect()
    }

    pub fn by_slug(&self, slug: &str) -> Option<&LoadedIndex> {
        self.indexes.iter().find(|i| i.index.slug == slug)
    }

    /// The published view showing `index`'s register.
    pub fn register_view(&self, index: &LoadedIndex) -> Option<PlaceView> {
        let register = self.registers.iter().find(|(r, _)| r.file == index.index.register)?.0;
        self.views.iter().find(|view| view.slug == register.view).cloned()
    }
}

/// The URL value of the non-letter group.
pub const NON_LETTER: &str = "#";
