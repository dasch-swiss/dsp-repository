//! The edition header's links, resolved once per project at presenter
//! start from the project's header list (`ir::header`) and what the
//! presenter serves: its published views, its search and its loaded
//! index pages.

use super::index::IndexLink;
use super::project_root::ProjectRoot;
use super::Here;
use crate::ir::header::{HeaderEntry, HeaderTarget};
use crate::ir::types::ViewId;

/// One link of the edition header.
#[derive(Debug, Clone)]
pub struct HeaderLink {
    pub label: String,
    pub href: String,
    /// The pages it is marked current on.
    pub target: HeaderTarget,
}

impl HeaderLink {
    /// Whether a page that is `here` is the page this link stands for.
    pub fn marks(&self, here: Here<'_>) -> bool {
        match (&self.target, here) {
            (HeaderTarget::View(name), Here::View(view)) => name == view,
            (HeaderTarget::Index(slug), Here::Index(index)) => slug == index,
            (HeaderTarget::Search, Here::Search) => true,
            _ => false,
        }
    }
}

/// The header's links. A declared list gives its entries in order, each
/// leaving out what the presenter does not serve: a view not published, an
/// index not loaded, the search when there is none. An empty list gives
/// the search when there is one, then every loaded index page.
pub fn resolve(
    entries: &[HeaderEntry],
    root: &ProjectRoot,
    views: &[(ViewId, String, String)],
    search: bool,
    indexes: &[IndexLink],
) -> Vec<HeaderLink> {
    let search_link = || HeaderLink {
        label: "Search".into(),
        href: root.search(),
        target: HeaderTarget::Search,
    };
    let index_link = |index: &IndexLink| HeaderLink {
        label: index.name.clone(),
        href: root.index(&index.slug),
        target: HeaderTarget::Index(index.slug.clone()),
    };
    if entries.is_empty() {
        return search
            .then(search_link)
            .into_iter()
            .chain(indexes.iter().map(index_link))
            .collect();
    }
    entries
        .iter()
        .filter_map(|entry| {
            let link = match entry.target()? {
                HeaderTarget::View(name) => {
                    let (_, _, label) = views.iter().find(|(_, n, _)| *n == name)?;
                    HeaderLink {
                        label: label.clone(),
                        href: root.view(&name),
                        target: HeaderTarget::View(name),
                    }
                }
                HeaderTarget::Index(slug) => index_link(indexes.iter().find(|i| i.slug == slug)?),
                HeaderTarget::Search => search.then(search_link)?,
            };
            Some(HeaderLink { label: entry.label.clone().unwrap_or(link.label), ..link })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presenter::Base;

    fn entry(view: Option<&str>, index: Option<&str>, search: bool) -> HeaderEntry {
        HeaderEntry {
            view: view.map(Into::into),
            index: index.map(Into::into),
            search,
            label: None,
        }
    }

    fn shown(links: &[HeaderLink]) -> Vec<(&str, &str)> {
        links.iter().map(|l| (l.label.as_str(), l.href.as_str())).collect()
    }

    fn views() -> Vec<(ViewId, String, String)> {
        vec![(ViewId(1), "briefe".into(), "Briefe".into())]
    }

    fn indexes() -> Vec<IndexLink> {
        vec![IndexLink { name: "Personen".into(), slug: "personen".into() }]
    }

    #[test]
    fn without_a_list_the_header_is_the_search_then_every_index() {
        let root = ProjectRoot::new(&Base::default(), "083C");
        let links = resolve(&[], &root, &views(), true, &indexes());
        assert_eq!(
            shown(&links),
            [("Search", "/083C/search"), ("Personen", "/083C/index/personen")]
        );
    }

    #[test]
    fn a_declared_list_keeps_its_order_and_labels_and_what_is_served() {
        let root = ProjectRoot::new(&Base::default(), "083C");
        let entries = [
            entry(None, Some("personen"), false),
            HeaderEntry {
                label: Some("Letters".into()),
                ..entry(Some("briefe"), None, false)
            },
            entry(Some("entwurf"), None, false),
            entry(None, None, true),
        ];
        assert_eq!(
            shown(&resolve(&entries, &root, &views(), true, &indexes())),
            [
                ("Personen", "/083C/index/personen"),
                ("Letters", "/083C/briefe"),
                ("Search", "/083C/search"),
            ]
        );
        assert_eq!(
            shown(&resolve(&entries, &root, &views(), false, &indexes())),
            [("Personen", "/083C/index/personen"), ("Letters", "/083C/briefe")]
        );
    }
}
