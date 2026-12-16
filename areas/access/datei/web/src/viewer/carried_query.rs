//! The reading state a link carries from one page of a view to the next:
//! the hidden columns (`hide`), the hidden slots (`hide-slot`), each in
//! the canonical form of the view, and the presenter's side panel the reader
//! chose (`panel`) with the groups of it the reader opened (`toc-open`)
//! or closed (`toc-closed`) and the term narrowing its entries (`toc-q`),
//! and whether the reader hid the image pane (`pane=off`). The image and
//! viewer a trigger route names (`image`, `viewer`) are the request's own
//! and never carried, so the next unit opens on its own initial image.
//! Built once per request; every link and
//! control writes it from here. `pairs` hands out the raw values (a form's
//! hidden input is encoded by the browser on submit); `to_query_suffix`
//! encodes them once, for a URL.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use super::dt_printer::RequestParams;
use super::hidden::HiddenNames;
use crate::config::{Toggle, ToggleOption};
use crate::ir::page_setup::HideableSlot;
use crate::ir::{IrError, ViewId};
use crate::processing::realisation::{active_option, SelectedLevels};
use crate::processing::substitution::RealisationRender;
use crate::ReadHandle;

/// The query names of the unit's reading state besides the toggles
/// (`datei-{name}`); a view-scoped search carries the same names.
pub const HIDE_PARAM: &str = "hide";
pub const HIDE_SLOT_PARAM: &str = "hide-slot";
pub const PANEL_PARAM: &str = "panel";
/// The keys of the panel's groups a reader opened.
pub const GROUP_OPEN_PARAM: &str = "toc-open";
/// The keys of the panel's groups a reader closed.
pub const GROUP_CLOSED_PARAM: &str = "toc-closed";
/// The term a reader narrows the panel's entries by.
pub const GROUP_FILTER_PARAM: &str = "toc-q";
/// Whether the reader hid the view's image pane: [`PANE_OFF`] hides it.
pub const PANE_PARAM: &str = "pane";
/// The [`PANE_PARAM`] value that hides the pane; any other is ignored.
pub const PANE_OFF: &str = "off";

/// The panel's groups the reader opened and those they closed, and the
/// term they narrow its entries by. A key is stable for the same TOC or
/// table across units. Each list is written sorted, without repeats, and a
/// key is in at most one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GroupStates {
    open: HiddenNames,
    closed: HiddenNames,
    /// The term, trimmed; empty when none is set.
    filter: String,
}

impl GroupStates {
    pub(crate) fn from_query_map(query: &HashMap<String, String>) -> Self {
        Self {
            open: HiddenNames::from_query_map(query, GROUP_OPEN_PARAM).sorted(),
            closed: HiddenNames::from_query_map(query, GROUP_CLOSED_PARAM).sorted(),
            filter: query.get(GROUP_FILTER_PARAM).map(|t| t.trim().to_string()).unwrap_or_default(),
        }
    }

    /// The term narrowing the panel's entries; empty when none is set.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Whether the group `key` shows its children: unless the reader
    /// closed it, when they opened it or it holds the entry on screen.
    pub fn shown_open(&self, key: &str, holds_current: bool) -> bool {
        !self.closed.contains(key) && (holds_current || self.open.contains(key))
    }

    /// These states with the group `key` listed as opened, or as closed.
    fn with(&self, key: &str, open: bool) -> Self {
        if open {
            Self {
                open: self.open.with(key).sorted(),
                closed: self.closed.without(key),
                filter: self.filter.clone(),
            }
        } else {
            Self {
                open: self.open.without(key),
                closed: self.closed.with(key).sorted(),
                filter: self.filter.clone(),
            }
        }
    }
}

/// A reader toggle as the request resolved it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToggleState {
    pub name: String,
    /// The chosen option name, or `off` for an unchecked checkbox.
    pub state: String,
    pub default: String,
}

impl ToggleState {
    fn is_default(&self) -> bool {
        self.state == self.default
    }
}

/// The state a toggle starts in: a select's `default`, a checkbox's `off`.
fn toggle_default(toggle: &Toggle) -> String {
    toggle
        .default
        .clone()
        .unwrap_or_else(|| crate::processing::toggles::RESERVED_OPTION.to_string())
}

/// Each toggle's state: the option [`active_option`] holds for the request's
/// value, else `off`.
fn resolve_toggle_states(toggles: &[Toggle], request_value: impl Fn(&str) -> Option<String>) -> Vec<ToggleState> {
    toggles
        .iter()
        .map(|toggle| {
            let value = request_value(&crate::prefix::toggle_param(&toggle.name));
            let state = active_option(toggle, value.as_deref())
                .map_or_else(|| crate::processing::toggles::RESERVED_OPTION.to_string(), |o| o.name.clone());
            ToggleState {
                name: toggle.name.clone(),
                state,
                default: toggle_default(toggle),
            }
        })
        .collect()
}

/// The view's toggles as `query` resolves them, and what substitution reads at the options they
/// hold.
fn resolve_toggles_and_realisation(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    query: &HashMap<String, String>,
) -> Result<(Vec<ToggleState>, RealisationRender), IrError> {
    let view_toggles = crate::ir::view_config::resolve_toggles(conn, view_id)?;
    let toggles = resolve_toggle_states(&view_toggles, |key| query.get(key).cloned());
    let realisation = resolve_realisation(conn, view_id, &view_toggles, &toggles)?;
    Ok((toggles, realisation))
}

/// What substitution reads, from the project's declaration, the view's
/// settings and the options the resolved toggle `states` hold.
fn resolve_realisation(
    conn: &ReadHandle<'_>,
    view_id: ViewId,
    toggles: &[Toggle],
    states: &[ToggleState],
) -> Result<RealisationRender, IrError> {
    crate::ir::view_config::resolve_realisation_render(conn, view_id, &held_options(toggles, states))
}

/// The option each toggle holds in its resolved state, in toggle order; a
/// toggle at `off` holds none.
fn held_options<'a>(toggles: &'a [Toggle], states: &[ToggleState]) -> Vec<&'a ToggleOption> {
    toggles
        .iter()
        .zip(states)
        .filter_map(|(toggle, state)| toggle.options.iter().find(|o| o.name == state.state))
        .collect()
}

/// `view_id`'s toggles in their default states, as request parameters:
/// what a reader arriving with no query holds.
pub(crate) fn default_toggle_params(conn: &ReadHandle<'_>, view_id: ViewId) -> Result<RequestParams, IrError> {
    let toggles = resolve_toggle_states(&crate::ir::view_config::resolve_toggles(conn, view_id)?, |_| None);
    let carried = CarriedQuery { toggles, ..CarriedQuery::of("", "") };
    Ok(carried.overlay(&RequestParams::default()))
}

/// The panel beside the text: the view's finder, its TOC, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Finder,
    Toc,
    None,
}

impl Panel {
    pub fn as_str(self) -> &'static str {
        match self {
            Panel::Finder => "finder",
            Panel::Toc => "toc",
            Panel::None => "none",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        [Panel::Finder, Panel::Toc, Panel::None]
            .into_iter()
            .find(|panel| panel.as_str() == value)
    }
}

/// The panels a view has: whether it has a finder, a panel TOC, and
/// whether that TOC is one a reader can switch off while the view has no
/// finder (every link of it names this view).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PanelSet {
    pub finder: bool,
    pub toc: bool,
    pub toc_own: bool,
}

impl PanelSet {
    /// The TOC can be switched: beside a finder, any TOC; alone, the
    /// view's own.
    pub fn toc_switchable(self) -> bool {
        self.toc && (self.finder || self.toc_own)
    }

    /// The panel switch is offered when the view has a panel to switch.
    pub fn switchable(self) -> bool {
        self.finder || self.toc_switchable()
    }

    /// The panel shown when the reader chose `chosen`; with no choice,
    /// the TOC, else the finder.
    pub fn shown(self, chosen: Option<Panel>) -> Panel {
        chosen.unwrap_or(if self.toc {
            Panel::Toc
        } else if self.finder {
            Panel::Finder
        } else {
            Panel::None
        })
    }
}

#[derive(Debug, Default, Clone)]
pub struct CarriedQuery {
    columns: HiddenNames,
    slots: HiddenNames,
    /// The view's slots a reader can show or hide, in grid order.
    hideable: Vec<HideableSlot>,
    /// The view's slots shown in a popover (`view.popover_slots`).
    popover: Vec<String>,
    /// The panel the request chose, when the view has it.
    panel: Option<Panel>,
    /// The state of the panel's groups.
    groups: GroupStates,
    /// The view's reader toggles as resolved, in definition order.
    toggles: Vec<ToggleState>,
    /// What substitution reads for this request: the declaration, the level
    /// each realisation shows and the view's settings.
    realisation: RealisationRender,
    /// Whether the reader hid the image pane; only on a view with one.
    pane_hidden: bool,
}

impl CarriedQuery {
    /// The request's `hide` and `hide-slot`, canonical for `view_id`:
    /// `hide` against the union column axis, `hide-slot` against the
    /// hideable slots; each reader toggle from its `datei-{name}` value; the
    /// panel's groups, with `toc-q` only when the view's panel has a fast
    /// filter (`panel.filter_label`).
    pub fn for_view(conn: &ReadHandle<'_>, view_id: ViewId, query: &HashMap<String, String>) -> Result<Self, IrError> {
        let (toggles, realisation) = resolve_toggles_and_realisation(conn, view_id, query)?;
        let axis = crate::ir::driven_grid_read::union_axis(conn, view_id)?;
        let hideable = crate::ir::page_setup::list_hideable_slots(conn, view_id)?;
        let slot_names: Vec<String> = hideable.iter().map(|slot| slot.name.clone()).collect();
        let mut groups = GroupStates::from_query_map(query);
        let pane_hidden = query.get(PANE_PARAM).is_some_and(|value| value == PANE_OFF)
            && crate::ir::image_viewer::resolve_image_viewers(conn, view_id)?
                .iter()
                .any(|viewer| viewer.place == crate::ir::image_viewer::ViewerPlace::Pane);
        if crate::ir::view_config::resolve_panel_filter_label(conn, view_id)?.is_none() {
            groups.filter.clear();
        }
        Ok(Self {
            columns: HiddenNames::from_query_map(query, HIDE_PARAM).canonical(&axis),
            slots: HiddenNames::from_query_map(query, HIDE_SLOT_PARAM).canonical(&slot_names),
            hideable,
            popover: crate::ir::view_config::resolve_popover_slots(conn, view_id)?,
            panel: None,
            groups,
            toggles,
            realisation,
            pane_hidden,
        })
    }

    /// What substitution reads for a request of `view_id` holding `query`: [`Self::for_view`]'s
    /// [`Self::realisation`] without the rest of the carried query.
    pub fn realisation_for(
        conn: &ReadHandle<'_>,
        view_id: ViewId,
        query: &HashMap<String, String>,
    ) -> Result<RealisationRender, IrError> {
        resolve_toggles_and_realisation(conn, view_id, query).map(|(_, realisation)| realisation)
    }

    /// Take the request's `panel` when the view has that panel to show or
    /// hide; drop it otherwise, as an unknown slot name is. An unknown
    /// value is ignored.
    pub fn with_panel(mut self, panels: PanelSet, query: &HashMap<String, String>) -> Self {
        self.panel = query
            .get(PANEL_PARAM)
            .and_then(|value| Panel::parse(value))
            .filter(|panel| match panel {
                Panel::Finder => panels.finder,
                Panel::Toc => panels.toc_switchable(),
                Panel::None => panels.switchable(),
            });
        self
    }

    /// This query with `panel` chosen, for a link that shows or collapses
    /// the panel; the caller offers only a panel the view has.
    pub fn choosing(&self, panel: Panel) -> Self {
        Self { panel: Some(panel), ..self.clone() }
    }

    /// Raw `hide` and `hide-slot` values, taken as already canonical and
    /// with no hideable slots: for tests that need a carried query without
    /// a view. Public for the presenter's unit tests.
    #[doc(hidden)]
    pub fn of(columns: &str, slots: &str) -> Self {
        Self {
            columns: HiddenNames::parse(columns),
            slots: HiddenNames::parse(slots),
            hideable: Vec::new(),
            popover: Vec::new(),
            panel: None,
            groups: GroupStates::default(),
            toggles: Vec::new(),
            realisation: RealisationRender::default(),
            pane_hidden: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn of_toggles(toggles: &[Toggle], query: &HashMap<String, String>) -> Self {
        Self {
            toggles: resolve_toggle_states(toggles, |key| query.get(key).cloned()),
            ..Self::of("", "")
        }
    }

    /// The resolved toggles in definition order, defaults included.
    pub fn toggle_states(&self) -> &[ToggleState] {
        &self.toggles
    }

    /// The level each realisation shows for this request.
    pub fn selected_levels(&self) -> &SelectedLevels {
        self.realisation.selected()
    }

    /// What substitution reads for this request.
    pub fn realisation(&self) -> &RealisationRender {
        &self.realisation
    }

    /// `params` with each of the view's toggles holding its resolved
    /// state; every other key, an undefined `datei-` one included, passes
    /// through unchanged. A view with no toggles hands back `params` itself.
    pub fn overlay(&self, params: &RequestParams) -> RequestParams {
        if self.toggles.is_empty() {
            return params.clone();
        }
        let mut overlaid = (*params.0).clone();
        for toggle in &self.toggles {
            overlaid.insert(crate::prefix::toggle_param(&toggle.name), toggle.state.clone());
        }
        RequestParams(Arc::new(overlaid))
    }

    pub fn hidden_columns(&self) -> &HiddenNames {
        &self.columns
    }

    pub fn hidden_slots(&self) -> &HiddenNames {
        &self.slots
    }

    /// The slots shown in a popover, in the order the view lists them.
    pub fn popover_slots(&self) -> &[String] {
        &self.popover
    }

    /// Whether `slot` is shown in a popover, not hidden or shown.
    pub fn is_popover_slot(&self, slot: &str) -> bool {
        self.popover.iter().any(|name| name == slot)
    }

    pub fn hideable_slots(&self) -> &[HideableSlot] {
        &self.hideable
    }

    /// The panel the request chose; `None` when it chose none.
    pub fn panel(&self) -> Option<Panel> {
        self.panel
    }

    /// The state of the panel's groups.
    pub fn groups(&self) -> &GroupStates {
        &self.groups
    }

    /// This query with the panel's group `key` opened or closed.
    pub fn with_group(&self, key: &str, open: bool) -> Self {
        Self { groups: self.groups.with(key, open), ..self.clone() }
    }

    /// Whether the reader hid the view's image pane.
    pub fn pane_hidden(&self) -> bool {
        self.pane_hidden
    }

    /// This query with the image pane hidden or shown.
    pub fn with_pane_hidden(&self, hidden: bool) -> Self {
        Self { pane_hidden: hidden, ..self.clone() }
    }

    /// This query with no term narrowing the panel.
    pub fn without_filter(&self) -> Self {
        let groups = GroupStates { filter: String::new(), ..self.groups.clone() };
        Self { groups, ..self.clone() }
    }

    /// The non-empty carried params, in the fixed order `hide`, `hide-slot`,
    /// `panel`, `toc-open`, `toc-closed`, `toc-q`, `pane`, then the non-default toggles as
    /// `datei-{name}`, with their values as the comma-joined raw names.
    pub fn pairs(&self) -> Vec<(Cow<'static, str>, String)> {
        let mut pairs = Vec::new();
        let columns = self.columns.to_value();
        if !columns.is_empty() {
            pairs.push((Cow::Borrowed(HIDE_PARAM), columns));
        }
        let slots = self.slots.to_value();
        if !slots.is_empty() {
            pairs.push((Cow::Borrowed(HIDE_SLOT_PARAM), slots));
        }
        if let Some(panel) = self.panel {
            pairs.push((Cow::Borrowed(PANEL_PARAM), panel.as_str().to_string()));
        }
        if !self.groups.open.is_empty() {
            pairs.push((Cow::Borrowed(GROUP_OPEN_PARAM), self.groups.open.to_value()));
        }
        if !self.groups.closed.is_empty() {
            pairs.push((Cow::Borrowed(GROUP_CLOSED_PARAM), self.groups.closed.to_value()));
        }
        if !self.groups.filter.is_empty() {
            pairs.push((Cow::Borrowed(GROUP_FILTER_PARAM), self.groups.filter.clone()));
        }
        if self.pane_hidden {
            pairs.push((Cow::Borrowed(PANE_PARAM), PANE_OFF.to_string()));
        }
        for toggle in self.toggles.iter().filter(|t| !t.is_default()) {
            pairs.push((Cow::Owned(crate::prefix::toggle_param(&toggle.name)), toggle.state.clone()));
        }
        pairs
    }

    /// `&hide=…&hide-slot=…&panel=…&toc-open=…&pane=off`, ready to append to a URL that
    /// already carries a param; empty when nothing is carried. Each name is
    /// percent-encoded; the commas between them are not.
    pub fn to_query_suffix(&self) -> String {
        let mut suffix: String = [(HIDE_PARAM, &self.columns), (HIDE_SLOT_PARAM, &self.slots)]
            .into_iter()
            .filter(|(_, names)| !names.is_empty())
            .map(|(key, names)| format!("&{key}={}", names.to_query_value()))
            .collect();
        if let Some(panel) = self.panel {
            suffix.push_str(&format!("&{PANEL_PARAM}={}", panel.as_str()));
        }
        if !self.groups.open.is_empty() {
            suffix.push_str(&format!("&{GROUP_OPEN_PARAM}={}", self.groups.open.to_query_value()));
        }
        if !self.groups.closed.is_empty() {
            suffix.push_str(&format!("&{GROUP_CLOSED_PARAM}={}", self.groups.closed.to_query_value()));
        }
        if !self.groups.filter.is_empty() {
            suffix.push_str(&format!("&{GROUP_FILTER_PARAM}={}", urlencoding::encode(&self.groups.filter)));
        }
        if self.pane_hidden {
            suffix.push_str(&format!("&{PANE_PARAM}={PANE_OFF}"));
        }
        for toggle in self.toggles.iter().filter(|t| !t.is_default()) {
            suffix.push_str(&format!(
                "&{}={}",
                urlencoding::encode(&crate::prefix::toggle_param(&toggle.name)),
                urlencoding::encode(&toggle.state)
            ));
        }
        suffix
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carried(columns: &str, slots: &str) -> CarriedQuery {
        CarriedQuery::of(columns, slots)
    }

    fn plain(c: &CarriedQuery) -> Vec<(String, String)> {
        c.pairs().into_iter().map(|(key, value)| (key.into_owned(), value)).collect()
    }

    fn options(names: &[&str]) -> Vec<ToggleOption> {
        names.iter().map(|name| ToggleOption::new(*name, *name)).collect()
    }

    fn select(name: &str, names: &[&str], default: &str) -> Toggle {
        Toggle {
            name: name.to_string(),
            label: name.to_string(),
            options: options(names),
            default: Some(default.to_string()),
        }
    }

    fn checkbox(name: &str) -> Toggle {
        Toggle {
            name: name.to_string(),
            label: name.to_string(),
            options: options(&["on"]),
            default: None,
        }
    }

    fn view_toggles() -> Vec<Toggle> {
        vec![select("script", &["roman", "fraktur"], "roman"), checkbox("notes")]
    }

    fn resolved(query: &str) -> CarriedQuery {
        let request: HashMap<String, String> = query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let mut c = carried("", "");
        c.toggles = resolve_toggle_states(&view_toggles(), |key| request.get(key).cloned());
        c
    }

    fn params(pairs: &[(&str, &str)]) -> RequestParams {
        RequestParams::from_query_map(&map(pairs))
    }

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn states(c: &CarriedQuery) -> Vec<(&str, &str)> {
        c.toggle_states().iter().map(|t| (t.name.as_str(), t.state.as_str())).collect()
    }

    #[test]
    fn nothing_carried_is_an_empty_suffix_and_no_pairs() {
        let c = CarriedQuery::default();
        assert_eq!(c.to_query_suffix(), "");
        assert_eq!(plain(&c), Vec::<(String, String)>::new());
    }

    #[test]
    fn the_suffix_and_the_pairs_agree() {
        let c = carried("w1,w2", "toc");
        assert_eq!(
            plain(&c),
            vec![
                ("hide".to_string(), "w1,w2".to_string()),
                ("hide-slot".to_string(), "toc".to_string())
            ]
        );
        assert_eq!(c.to_query_suffix(), "&hide=w1,w2&hide-slot=toc");
    }

    #[test]
    fn the_pairs_are_raw_and_the_suffix_encodes_each_name() {
        let c = carried("a b,c&d", "");
        assert_eq!(plain(&c), vec![("hide".to_string(), "a b,c&d".to_string())]);
        assert_eq!(c.to_query_suffix(), "&hide=a%20b,c%26d");
    }

    fn query(panel: &str) -> HashMap<String, String> {
        HashMap::from([("panel".to_string(), panel.to_string())])
    }

    const TOC_ONLY: PanelSet = PanelSet { finder: false, toc: true, toc_own: true };
    const FINDER_AND_TOC: PanelSet = PanelSet { finder: true, toc: true, toc_own: false };

    #[test]
    fn a_chosen_panel_rides_last_in_both() {
        let c = carried("w1", "").with_panel(TOC_ONLY, &query("none"));
        assert_eq!(
            plain(&c),
            vec![
                ("hide".to_string(), "w1".to_string()),
                ("panel".to_string(), "none".to_string())
            ]
        );
        assert_eq!(c.to_query_suffix(), "&hide=w1&panel=none");
    }

    #[test]
    fn a_panel_the_view_does_not_have_is_dropped() {
        let none = PanelSet::default();
        for value in ["finder", "toc", "none"] {
            assert_eq!(carried("", "").with_panel(none, &query(value)).panel(), None);
        }
        assert_eq!(carried("", "").with_panel(TOC_ONLY, &query("finder")).panel(), None);
        let foreign_toc = PanelSet { finder: false, toc: true, toc_own: false };
        for value in ["toc", "none"] {
            assert_eq!(carried("", "").with_panel(foreign_toc, &query(value)).panel(), None);
        }
        let finder_only = PanelSet { finder: true, toc: false, toc_own: false };
        assert_eq!(carried("", "").with_panel(finder_only, &query("toc")).panel(), None);
    }

    #[test]
    fn a_finder_makes_any_toc_switchable() {
        for value in ["finder", "toc", "none"] {
            assert_eq!(
                carried("", "")
                    .with_panel(FINDER_AND_TOC, &query(value))
                    .panel()
                    .map(Panel::as_str),
                Some(value)
            );
        }
    }

    #[test]
    fn an_unknown_panel_value_is_ignored() {
        assert_eq!(carried("", "").with_panel(TOC_ONLY, &query("sidebar")).panel(), None);
    }

    #[test]
    fn the_shown_panel_defaults_to_the_toc_then_the_finder() {
        assert_eq!(FINDER_AND_TOC.shown(None), Panel::Toc);
        assert_eq!(TOC_ONLY.shown(None), Panel::Toc);
        let finder_only = PanelSet { finder: true, toc: false, toc_own: false };
        assert_eq!(finder_only.shown(None), Panel::Finder);
        assert_eq!(PanelSet::default().shown(None), Panel::None);
        assert_eq!(FINDER_AND_TOC.shown(Some(Panel::Finder)), Panel::Finder);
    }

    #[test]
    fn a_param_with_no_value_is_left_out() {
        assert_eq!(carried("", "toc").to_query_suffix(), "&hide-slot=toc");
        assert_eq!(carried("w1", "").to_query_suffix(), "&hide=w1");
    }

    #[test]
    fn a_default_toggle_is_left_out_of_pairs_and_suffix() {
        let c = resolved("datei-script=roman");
        assert_eq!(states(&c), vec![("script", "roman"), ("notes", "off")]);
        assert_eq!(plain(&c), Vec::<(String, String)>::new());
        assert_eq!(c.to_query_suffix(), "");
    }

    #[test]
    fn a_non_default_toggle_follows_the_panel_in_pairs_and_suffix() {
        let mut c = resolved("datei-script=fraktur&datei-notes=on")
            .with_panel(TOC_ONLY, &HashMap::from([("panel".to_string(), "none".to_string())]));
        c.columns = HiddenNames::parse("w1");
        assert_eq!(
            plain(&c),
            vec![
                ("hide".to_string(), "w1".to_string()),
                ("panel".to_string(), "none".to_string()),
                ("datei-script".to_string(), "fraktur".to_string()),
                ("datei-notes".to_string(), "on".to_string()),
            ]
        );
        assert_eq!(c.to_query_suffix(), "&hide=w1&panel=none&datei-script=fraktur&datei-notes=on");
    }

    #[test]
    fn an_unknown_toggle_value_falls_back_to_the_default() {
        let c = resolved("datei-script=gothic&datei-notes=off");
        assert_eq!(states(&c), vec![("script", "roman"), ("notes", "off")]);
    }

    #[test]
    fn an_unchecked_checkbox_is_off_and_a_checked_one_is_on() {
        assert_eq!(states(&resolved(""))[1], ("notes", "off"));
        assert_eq!(states(&resolved("datei-notes=on"))[1], ("notes", "on"));
    }

    #[test]
    fn the_overlay_resolves_defined_toggles_and_passes_every_other_key_through() {
        let c = resolved("datei-script=fraktur");
        let overlaid = c.overlay(&params(&[("datei-script", "gothic"), ("datei-ghost", "1"), ("hide", "w1")]));
        assert_eq!(
            *overlaid.0,
            map(&[
                ("datei-script", "fraktur"),
                ("datei-notes", "off"),
                ("datei-ghost", "1"),
                ("hide", "w1"),
            ])
        );
        assert_eq!(plain(&c), vec![("datei-script".to_string(), "fraktur".to_string())]);
    }

    #[test]
    fn the_overlay_resolves_to_the_same_state_again() {
        let c = resolved("datei-script=gothic&datei-notes=on");
        let overlaid = c.overlay(&params(&[("datei-script", "gothic"), ("datei-notes", "on")]));
        let again = resolve_toggle_states(&view_toggles(), |key| overlaid.0.get(key).cloned());
        assert_eq!(again, c.toggle_states());
        assert_eq!(*c.overlay(&overlaid).0, *overlaid.0);
    }

    #[test]
    fn a_view_without_toggles_shares_the_request_params() {
        let request = params(&[("hide", "w1")]);
        let overlaid = carried("", "").overlay(&request);
        assert!(Arc::ptr_eq(&request.0, &overlaid.0));
    }

    fn with_groups(open: &str) -> CarriedQuery {
        CarriedQuery {
            groups: GroupStates::from_query_map(&HashMap::from([("toc-open".to_string(), open.to_string())])),
            ..carried("w1", "")
        }
    }

    #[test]
    fn open_groups_round_trip_sorted_after_the_panel() {
        let c = with_groups("10,2,2");
        assert_eq!(
            c.pairs(),
            vec![
                (Cow::Borrowed("hide"), "w1".to_string()),
                (Cow::Borrowed("toc-open"), "2,10".to_string()),
            ]
        );
        assert_eq!(c.to_query_suffix(), "&hide=w1&toc-open=2,10");
        assert_eq!(carried("w1", "").to_query_suffix(), "&hide=w1");
    }

    #[test]
    fn the_filter_term_rides_after_the_groups_trimmed_and_encoded() {
        let c = CarriedQuery {
            groups: GroupStates::from_query_map(&map(&[("toc-closed", "3"), ("toc-q", "  Mei & Sö ")])),
            ..carried("w1", "")
        };
        assert_eq!(c.groups().filter(), "Mei & Sö");
        assert_eq!(
            plain(&c),
            vec![
                ("hide".to_string(), "w1".to_string()),
                ("toc-closed".to_string(), "3".to_string()),
                ("toc-q".to_string(), "Mei & Sö".to_string()),
            ]
        );
        assert_eq!(c.to_query_suffix(), "&hide=w1&toc-closed=3&toc-q=Mei%20%26%20S%C3%B6");
    }

    #[test]
    fn a_group_toggle_keeps_the_term_and_clearing_drops_only_it() {
        let c = CarriedQuery {
            groups: GroupStates::from_query_map(&map(&[("toc-q", "mei")])),
            ..carried("", "")
        };
        assert_eq!(c.with_group("2", true).to_query_suffix(), "&toc-open=2&toc-q=mei");
        assert_eq!(c.with_group("2", true).without_filter().to_query_suffix(), "&toc-open=2");
    }

    #[test]
    fn a_blank_term_is_none() {
        let groups = GroupStates::from_query_map(&map(&[("toc-q", "   ")]));
        assert_eq!(groups.filter(), "");
        assert_eq!(CarriedQuery { groups, ..carried("", "") }.to_query_suffix(), "");
    }

    #[test]
    fn a_group_is_listed_as_opened_or_as_closed() {
        let c = with_groups("2");
        let opened = c.with_group("7", true);
        assert_eq!(opened.to_query_suffix(), "&hide=w1&toc-open=2,7");
        let closed = opened.with_group("2", false);
        assert_eq!(closed.to_query_suffix(), "&hide=w1&toc-open=7&toc-closed=2");
        let reopened = closed.with_group("2", true);
        assert_eq!(reopened.to_query_suffix(), "&hide=w1&toc-open=2,7");
    }

    #[test]
    fn a_group_is_open_when_listed_or_holding_the_current_entry_unless_closed() {
        let c = with_groups("2");
        assert!(c.groups().shown_open("2", false));
        assert!(!c.groups().shown_open("7", false));
        assert!(c.groups().shown_open("7", true));
        let closed = c.with_group("7", false);
        assert!(!closed.groups().shown_open("7", true));
    }

    #[test]
    fn test_toggle_state_and_held_option_unknown_url_value_both_use_default() {
        let toggles = vec![select("t", &["a", "b"], "a")];
        let request = HashMap::from([("datei-t".to_string(), "zzz".to_string())]);
        let states = resolve_toggle_states(&toggles, |key| request.get(key).cloned());
        assert_eq!(states[0].state, "a");
        let held = held_options(&toggles, &states);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].name, "a");
    }
}
