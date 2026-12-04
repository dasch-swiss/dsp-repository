//! The one builder of the presenter's paths: every URL a page links to
//! starts from a [`ProjectRoot`].

use super::Base;
use crate::presenter::search_url::encode;

/// The root of one project's URLs: its already-encoded absolute path under
/// the presenter's [`Base`], with no trailing slash. Every segment appended
/// to it is encoded here, so a path built from it is never encoded again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRoot {
    base: Base,
    root: String,
    /// Whether the project is hidden: its pages carry the robots meta tag.
    hidden: bool,
}

impl ProjectRoot {
    /// The root of the project with this Shortcode, mounted under `base`.
    pub fn new(base: &Base, shortcode: &str) -> Self {
        ProjectRoot {
            base: base.clone(),
            root: format!("{}/{}", base.as_str(), encode(shortcode)),
            hidden: false,
        }
    }

    /// The same root, for a project that is hidden or not.
    pub fn with_hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Whether the project is hidden.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// The base the presenter is mounted under.
    pub fn base(&self) -> &Base {
        &self.base
    }

    /// The project's start page; also the encoded root, for a caller that
    /// appends its own encoded segments.
    pub fn project(&self) -> &str {
        &self.root
    }

    /// A view's reading route, without a unit.
    pub fn view(&self, slug: &str) -> String {
        format!("{}/{}", self.root, encode(slug))
    }

    /// The reading route of unit `n` of a view.
    pub fn chunk(&self, view: &str, n: usize) -> String {
        format!("{}/chunk/{n}", self.view(view))
    }

    /// A view's stylesheet.
    pub fn view_css(&self, view: &str) -> String {
        format!("{}/css", self.view(view))
    }

    /// The project's theme stylesheet.
    pub fn theme_css(&self) -> String {
        format!("{}/theme.css", self.root)
    }

    /// The project's logo.
    pub fn logo(&self) -> String {
        format!("{}/logo.svg", self.root)
    }

    /// The reader search.
    pub fn search(&self) -> String {
        format!("{}/search", self.root)
    }

    /// An index's page.
    pub fn index(&self, slug: &str) -> String {
        format!("{}/index/{}", self.root, encode(slug))
    }

    /// One entity page of an index.
    pub fn entity(&self, slug: &str, id: &str) -> String {
        format!("{}/{}", self.index(slug), encode(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_built_from_the_encoded_root() {
        let root = ProjectRoot::new(&Base::default(), "0002");
        assert_eq!(root.project(), "/0002");
        assert_eq!(root.view("briefe"), "/0002/briefe");
        assert_eq!(root.chunk("briefe", 3), "/0002/briefe/chunk/3");
        assert_eq!(root.view_css("briefe"), "/0002/briefe/css");
        assert_eq!(root.search(), "/0002/search");
        assert_eq!(root.index("people"), "/0002/index/people");
        assert_eq!(root.entity("people", "a b"), "/0002/index/people/a%20b");
    }

    #[test]
    fn paths_start_with_the_base() {
        let base: Base = "/edition/base".parse().unwrap();
        let root = ProjectRoot::new(&base, "0002");
        assert_eq!(root.project(), "/edition/base/0002");
        assert_eq!(root.chunk("briefe", 3), "/edition/base/0002/briefe/chunk/3");
    }
}
