//! The reading state of a view's page: everything the page's chrome
//! carries from one unit to the next. Every chrome link (Prev/Next, the
//! TOC entries into the view) and every chrome form's hidden inputs (the
//! unit filter, the panel and slot toggles) are written from here, so no
//! site joins query strings of its own. Links inside the edition body
//! carry the [`CarriedQuery`] alone. The finder state rides beside it, so a
//! click on a unit keeps the list as the reader left it.

use super::finder::FinderRequest;
use super::project_root::ProjectRoot;
use crate::presenter::search_url::encode;
use crate::viewer::carried_query::{CarriedQuery, Panel};
use crate::viewer::entity_links::EntityLinks;
use crate::viewer::focus::Focus;
use crate::viewer::slot_toggles::hidden_inputs;
use crate::viewer::HighlightSpec;

#[derive(Clone)]
pub struct ReadingState {
    pub carried: CarriedQuery,
    pub highlight: HighlightSpec,
    /// The finder's state, carried beside `carried`.
    pub find: FinderRequest,
    /// The element the request asks to focus; no link or form carries it.
    pub focus: Focus,
    /// The position of the unit the page shows.
    pub n: usize,
    /// Its declared window id, when the view pages windows.
    pub window_id: Option<String>,
}

impl ReadingState {
    /// The reading-route URL of the unit at `n`, addressed by its declared
    /// window id when it has one. A view that pages windows is navigated by
    /// id throughout — the TOC's entries and the arrows agree, and a
    /// regenerated driving file that shifts positions leaves both resolving
    /// to the same units. Every other unit model has no id to use, so it
    /// keeps the position. Both forms carry the highlight and the carried
    /// query.
    pub fn href(&self, root: &ProjectRoot, view: &str, n: usize, window_id: Option<&str>) -> String {
        let Some(window_id) = window_id else {
            // The suffixes open with `&`, so the first needs a `?` to
            // attach to.
            let query = format!("{}{}", self.highlight.to_query_suffix(), self.suffix()).replacen('&', "?", 1);
            return format!("{}{query}", root.chunk(view, n));
        };
        format!(
            "{}?w={}{}{}",
            root.view(view),
            encode(window_id),
            self.highlight.to_query_suffix(),
            self.suffix()
        )
    }

    /// The route a trigger on this unit links to, ready to take its `image`
    /// and `viewer`: the unit's reading route with the reading state, the
    /// pane shown, so a trigger followed while the pane is hidden shows it
    /// with the image. It ends in `?` or `&`.
    pub fn trigger_route(&self, root: &ProjectRoot, view: &str) -> String {
        let shown = Self {
            carried: self.carried.with_pane_hidden(false),
            ..self.clone()
        };
        let route = shown.href(root, view, self.n, self.window_id.as_deref());
        let separator = if route.contains('?') { '&' } else { '?' };
        format!("{route}{separator}")
    }

    /// `links` as a render of this unit on its reading screen takes them,
    /// so that its triggers link their [`Self::trigger_route`]. Every render
    /// of the reading screen that can paint a trigger takes its links from
    /// here.
    pub fn trigger_links(&self, root: &ProjectRoot, view: &str, links: &EntityLinks) -> EntityLinks {
        links.clone().on_unit_route(self.trigger_route(root, view))
    }

    /// What a chrome link into the view appends to its URL: the carried
    /// query and the finder state, each opening with `&`.
    pub fn suffix(&self) -> String {
        let find = self.find.to_query();
        let find = if find.is_empty() { find } else { format!("&{find}") };
        format!("{}{find}", self.carried.to_query_suffix())
    }

    /// Where the show/hide forms of this unit submit, and the input that
    /// addresses the unit: a windowed view to `/{view}` with its `w`,
    /// otherwise to `/chunk/{n}`.
    pub fn form_target(&self, root: &ProjectRoot, view: &str) -> (String, Vec<(&'static str, String)>) {
        match &self.window_id {
            Some(id) => (root.view(view), vec![("w", id.clone())]),
            None => (root.chunk(view, self.n), Vec::new()),
        }
    }

    /// This state with the finder state `find`.
    pub fn with_find(&self, find: FinderRequest) -> Self {
        Self { find, ..self.clone() }
    }

    /// The reading-route URL of the unit on screen with the panel's group
    /// `key` opened or closed.
    pub fn group_href(&self, root: &ProjectRoot, view: &str, key: &str, open: bool) -> String {
        Self { carried: self.carried.with_group(key, open), ..self.clone() }.href(
            root,
            view,
            self.n,
            self.window_id.as_deref(),
        )
    }

    /// The reading-route URL of the unit on screen with `panel` chosen.
    pub fn panel_href(&self, root: &ProjectRoot, view: &str, panel: Panel) -> String {
        Self { carried: self.carried.choosing(panel), ..self.clone() }.href(
            root,
            view,
            self.n,
            self.window_id.as_deref(),
        )
    }

    /// The hidden inputs of a chrome form: `position`, the highlight and the
    /// carried query without `except`, the key the form's own controls set,
    /// then the finder state.
    pub fn hidden_inputs(&self, position: Vec<(&'static str, String)>, except: Option<&str>) -> Vec<(String, String)> {
        hidden_inputs(position, &self.highlight, &self.carried, except)
            .into_iter()
            .chain(self.find.pairs())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(code: &str) -> ProjectRoot {
        ProjectRoot::new(&crate::presenter::Base::default(), code)
    }

    fn state(carried: CarriedQuery, highlight: HighlightSpec) -> ReadingState {
        ReadingState {
            carried,
            highlight,
            find: FinderRequest::default(),
            focus: Focus::default(),
            n: 0,
            window_id: None,
        }
    }

    fn spec(elem: Option<&str>, hi: bool) -> HighlightSpec {
        HighlightSpec {
            elem: elem.map(str::to_string),
            highlight: hi,
            ..HighlightSpec::default()
        }
    }

    /// No spec → byte-identical to the plain path, so a reader without
    /// highlight params sees exactly the URLs they saw before.
    #[test]
    fn no_spec_yields_a_bare_path() {
        let s = state(CarriedQuery::default(), HighlightSpec::default());
        assert_eq!(s.href(&root("p"), "v", 3, None), "/p/v/chunk/3");
    }

    /// The suffix is built for appending to a URL that already has a
    /// query; here it is the first param, so the leading `&` must become
    /// `?` — and only the first one.
    #[test]
    fn the_first_separator_is_a_question_mark() {
        let s = state(CarriedQuery::default(), spec(Some("persname"), true));
        let url = s.href(&root("p"), "v", 3, None);
        assert_eq!(url, "/p/v/chunk/3?elem=persname&hi=true");
        assert_eq!(url.matches('?').count(), 1, "exactly one `?`: {url}");
    }

    /// A value containing `#` must be percent-encoded, or the URL would
    /// truncate at the fragment and the highlight silently vanish.
    #[test]
    fn a_hash_in_a_value_is_encoded() {
        let highlight = HighlightSpec {
            attr: Some("ref".into()),
            attr_value: Some("#KELLER.G".into()),
            highlight: true,
            ..HighlightSpec::default()
        };
        let url = state(CarriedQuery::default(), highlight).href(&root("p"), "v", 0, None);
        assert!(url.contains("attr-value=%23KELLER.G"), "got: {url}");
        assert!(!url.contains('#'), "no raw fragment marker: {url}");
    }

    /// With no highlight the carried query opens the query string; with
    /// both, the one `?` is the first separator and every other is `&`.
    #[test]
    fn the_carried_query_attaches_after_the_highlight_with_one_question_mark() {
        let carried = CarriedQuery::of("w1", "toc");
        assert_eq!(
            state(carried.clone(), HighlightSpec::default()).href(&root("p"), "v", 3, None),
            "/p/v/chunk/3?hide=w1&hide-slot=toc"
        );
        assert_eq!(
            state(carried, spec(Some("persname"), true)).href(&root("p"), "v", 3, None),
            "/p/v/chunk/3?elem=persname&hi=true&hide=w1&hide-slot=toc"
        );
    }

    /// A trigger's route keeps the reading state, shows the pane and ends
    /// ready for its own parameters.
    #[test]
    fn a_trigger_route_shows_the_pane_and_takes_parameters() {
        let s = state(CarriedQuery::of("w1", "").with_pane_hidden(true), HighlightSpec::default());
        assert_eq!(s.trigger_route(&root("p"), "v"), "/p/v/chunk/0?hide=w1&");
        let bare = state(CarriedQuery::default(), HighlightSpec::default());
        assert_eq!(bare.trigger_route(&root("p"), "v"), "/p/v/chunk/0?");
        let windowed = ReadingState { window_id: Some("W 3".into()), ..bare };
        assert_eq!(windowed.trigger_route(&root("p"), "v"), "/p/v?w=W%203&");
    }

    /// A windowed view's step is addressed by the window id.
    #[test]
    fn a_window_is_addressed_by_its_id() {
        let s = state(CarriedQuery::of("w1", ""), HighlightSpec::default());
        assert_eq!(s.href(&root("p"), "v", 3, Some("W 3")), "/p/v?w=W%203&hide=w1");
    }
}
