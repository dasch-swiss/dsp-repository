//! The edition header's links, resolved once per project at presenter
//! start from the project's header list (`ir::header`) and what the
//! presenter serves: its published views and its search.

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
            (HeaderTarget::Search, Here::Search) => true,
            _ => false,
        }
    }
}

/// The header's links. A declared list gives its entries in order, each
/// leaving out what the presenter does not serve: a view not published, the
/// search when there is none. An empty list gives the search when there is
/// one. `search` is the search's name, `None` when there is no search.
pub fn resolve(
    entries: &[HeaderEntry],
    root: &ProjectRoot,
    views: &[(ViewId, String, String)],
    search: Option<&str>,
) -> Vec<HeaderLink> {
    let search_link = |label: &str| HeaderLink {
        label: label.into(),
        href: root.search(),
        target: HeaderTarget::Search,
    };
    if entries.is_empty() {
        return search.map(search_link).into_iter().collect();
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
                HeaderTarget::Search => search.map(search_link)?,
            };
            Some(HeaderLink { label: entry.label.clone().unwrap_or(link.label), ..link })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presenter::Base;

    fn entry(view: Option<&str>, search: bool) -> HeaderEntry {
        HeaderEntry { view: view.map(Into::into), search, label: None }
    }

    fn shown(links: &[HeaderLink]) -> Vec<(&str, &str)> {
        links.iter().map(|l| (l.label.as_str(), l.href.as_str())).collect()
    }

    fn views() -> Vec<(ViewId, String, String)> {
        vec![(ViewId(1), "briefe".into(), "Briefe".into())]
    }

    #[test]
    fn without_a_list_the_header_is_the_search() {
        let root = ProjectRoot::new(&Base::default(), "083C");
        let links = resolve(&[], &root, &views(), Some("Search"));
        assert_eq!(shown(&links), [("Search", "/083C/search")]);
    }

    #[test]
    fn a_declared_list_keeps_its_order_and_labels_and_what_is_served() {
        let root = ProjectRoot::new(&Base::default(), "083C");
        let entries = [
            HeaderEntry {
                label: Some("Letters".into()),
                ..entry(Some("briefe"), false)
            },
            entry(Some("entwurf"), false),
            entry(None, true),
        ];
        assert_eq!(
            shown(&resolve(&entries, &root, &views(), Some("Search"))),
            [("Letters", "/083C/briefe"), ("Search", "/083C/search")]
        );
        assert_eq!(shown(&resolve(&entries, &root, &views(), None)), [("Letters", "/083C/briefe")]);
    }
}
