//! Realisation logic over the configuration: level derivation, place identity,
//! declaration analysis, element matching and the diplomatic search default.
//!
//! Pure over names; nothing here reads a document or a database. Callers
//! refer to realisations and levels by name only.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::OnceLock;

use crate::config::realisation::{
    LevelName, LevelSelector, Place, PlaceKind, Realisation, RealisationName, RealisationSearch, ViewRealisations,
    XmlName, NONE_LEVEL, TEXT_LEVEL,
};
use crate::config::{Toggle, ToggleOption};
use crate::ir::search_strings::{Sequence, Target};
use crate::processing::toggles::RESERVED_OPTION;

/// Element forms that diplomatic search does not find: the editorial ones.
const EDITORIAL_FORMS: [&str; 6] = ["corr", "reg", "expan", "ex", "supplied", "me:norm"];

/// A realisation list refused outright.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RealisationProblem {
    #[error("realisation name {name:?} is used more than once", name = .name.as_str())]
    DuplicateName { name: RealisationName },
}

/// A realisation list's shortcoming that does not stop the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealisationFinding {
    /// Two realisations declare the same place; the first is kept.
    DuplicatePlace {
        kept: RealisationName,
        dropped: RealisationName,
        place: String,
    },
    /// A realisation's `level` names no level the realisation has; it is ignored.
    UnknownProjectLevel { realisation: RealisationName, level: LevelName },
    /// A realisation's `search.diplomatic` names a level the realisation does
    /// not have; it is ignored.
    UnknownDiplomaticLevel { realisation: RealisationName, level: LevelName },
    /// A realisation's places do not all give the same levels.
    MixedLevelSets {
        realisation: RealisationName,
        places: Vec<(String, Vec<LevelName>)>,
    },
    /// Two toggles of one view bind the same realisation; when both are
    /// active the toggle declared first decides.
    ToggleOverlap {
        view: String,
        realisation: RealisationName,
        toggles: Vec<String>,
    },
    /// A view opts in to substitution on a realisation with no value place;
    /// the opt-in is ignored.
    SubstituteOnElementForms { view: String, realisation: RealisationName },
    /// A view opts in to substitution on a realisation for which it resolves
    /// no level without toggles (none set, or `all`) and no toggle option
    /// binds a named level.
    SubstituteWithoutLevel { view: String, realisation: RealisationName },
}

/// Refuse a list in which two realisations share a name; one problem per
/// repeated name.
pub fn validate(list: &[Realisation]) -> Result<(), Vec<RealisationProblem>> {
    let mut problems: Vec<RealisationProblem> = Vec::new();
    let mut seen: BTreeSet<&RealisationName> = BTreeSet::new();
    let mut reported: BTreeSet<&RealisationName> = BTreeSet::new();
    for r in list {
        if !seen.insert(r.name()) && reported.insert(r.name()) {
            problems.push(RealisationProblem::DuplicateName { name: r.name().clone() });
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// The levels one place gives, in order.
pub(crate) fn place_levels(place: &Place) -> Vec<LevelName> {
    let names: Vec<&str> = match place.kind() {
        PlaceKind::Value { attribute } => vec![TEXT_LEVEL, attribute.as_str()],
        PlaceKind::Pair { forms } => forms.iter().map(|f| f.as_str()).collect(),
        PlaceKind::Optional => vec![place.element().as_str(), NONE_LEVEL],
    };
    names.into_iter().map(LevelName::from_valid).collect()
}

fn union_levels<'a>(places: impl IntoIterator<Item = &'a Place>) -> Vec<LevelName> {
    let mut levels: Vec<LevelName> = Vec::new();
    for place in places {
        for l in place_levels(place) {
            if !levels.contains(&l) {
                levels.push(l);
            }
        }
    }
    levels
}

/// The levels of a realisation: its places' levels united, first seen first.
pub(crate) fn realisation_levels(realisation: &Realisation) -> Vec<LevelName> {
    union_levels(realisation.places())
}

/// Why a view setting or toggle binding does not fit the declaration, if it
/// does not: the realisation is not declared, or has no such level (`all`
/// fits every realisation).
pub fn check_binding(list: &[Realisation], realisation: &RealisationName, level: &LevelSelector) -> Result<(), String> {
    let Some(declared) = list.iter().find(|r| r.name() == realisation) else {
        return Err(format!("realisation {:?} is not declared", realisation.as_str()));
    };
    if let LevelSelector::Named(name) = level {
        let levels = realisation_levels(declared);
        if !levels.contains(name) {
            let have: Vec<&str> = levels.iter().map(|l| l.as_str()).collect();
            return Err(format!(
                "realisation {:?} has no level {:?}; its levels are {}",
                realisation.as_str(),
                name.as_str(),
                have.join(", ")
            ));
        }
    }
    Ok(())
}

/// The level each realisation shows, by realisation name; a realisation
/// that shows no level is absent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectedLevels(BTreeMap<RealisationName, LevelName>);

impl SelectedLevels {
    pub fn level_of(&self, realisation: &RealisationName) -> Option<&LevelName> {
        self.0.get(realisation)
    }

    /// The selected levels in realisation-name order.
    pub fn iter(&self) -> impl Iterator<Item = (&RealisationName, &LevelName)> {
        self.0.iter()
    }
}

fn selected(selector: &LevelSelector) -> Option<LevelName> {
    match selector {
        LevelSelector::All => None,
        LevelSelector::Named(name) => Some(name.clone()),
    }
}

/// The level a realisation shows when no toggle decides: the view's
/// setting, else the project's.
pub fn level_without_toggles(realisation: &AnalysedRealisation, view: &ViewRealisations) -> Option<LevelName> {
    let chosen = view
        .get(realisation.name())
        .and_then(|v| v.level.as_ref())
        .or(realisation.level());
    chosen.and_then(selected)
}

/// Whether a toggle option binds `realisation` to a named level.
fn binds_named_level(toggles: &[Toggle], realisation: &RealisationName) -> bool {
    toggles
        .iter()
        .flat_map(|toggle| &toggle.options)
        .any(|option| matches!(option.levels.get(realisation), Some(LevelSelector::Named(_))))
}

/// Whether a level shows a form: any level but `text`, the source's own text. `none` counts: it
/// hides an optional element.
pub fn is_form_level(level: &str) -> bool {
    level != TEXT_LEVEL
}

/// Whether some declared realisation can show a form in the view: the view's level, else the
/// project's, or a named level any toggle option binds, is a form level ([`is_form_level`]). A
/// request in such a view hides and spaces forms by the selected level, whether or not the view
/// substitutes.
pub fn reaches_a_form(decl: &Declaration, view: &ViewRealisations, toggles: &[Toggle]) -> bool {
    decl.realisations.iter().any(|realisation| {
        let by_default = level_without_toggles(realisation, view).is_some_and(|l| is_form_level(l.as_str()));
        let by_toggle = toggles
            .iter()
            .flat_map(|toggle| &toggle.options)
            .filter_map(|option| option.levels.get(realisation.name()))
            .any(|selector| matches!(selector, LevelSelector::Named(l) if is_form_level(l.as_str())));
        by_default || by_toggle
    })
}

/// The level each realisation shows: the binding of the first active toggle
/// option that binds it, else the view's setting, else the project's. `all`
/// at any scope selects no level and ends the search. `active` holds the
/// option each toggle holds, in toggle order; a toggle at the reserved
/// `off` is absent from it.
pub fn select_levels(decl: &Declaration, view: &ViewRealisations, active: &[&ToggleOption]) -> SelectedLevels {
    let mut levels = BTreeMap::new();
    for realisation in &decl.realisations {
        let from_toggle = active.iter().find_map(|option| option.levels.get(realisation.name()));
        let level = match from_toggle {
            Some(selector) => selected(selector),
            None => level_without_toggles(realisation, view),
        };
        if let Some(level) = level {
            levels.insert(realisation.name().clone(), level);
        }
    }
    SelectedLevels(levels)
}

/// One view's level per realisation, `None` where no level is selected.
pub type ViewLevels = Vec<(RealisationName, Option<LevelName>)>;

/// What the declaration leaves wanting in one view, and the level each
/// realisation shows there with no toggle deciding. `toggles` is `None`
/// when the view declares none; the levels are empty when nothing is
/// declared.
pub fn view_report(
    decl: &Declaration,
    view_name: &str,
    view_realisations: &ViewRealisations,
    toggles: Option<&[Toggle]>,
) -> (Vec<RealisationFinding>, ViewLevels) {
    let mut findings: Vec<RealisationFinding> = toggles
        .map(toggle_overlaps)
        .unwrap_or_default()
        .into_iter()
        .map(|(realisation, toggles)| RealisationFinding::ToggleOverlap {
            view: view_name.to_string(),
            realisation,
            toggles,
        })
        .collect();
    for realisation in &decl.realisations {
        if !view_realisations.get(realisation.name()).is_some_and(|v| v.substitute) {
            continue;
        }
        let has_value_place = realisation.places().iter().any(|p| matches!(p.kind(), PlaceKind::Value { .. }));
        if !has_value_place {
            findings.push(RealisationFinding::SubstituteOnElementForms {
                view: view_name.to_string(),
                realisation: realisation.name().clone(),
            });
        } else if level_without_toggles(realisation, view_realisations).is_none()
            && !toggles.is_some_and(|toggles| binds_named_level(toggles, realisation.name()))
        {
            findings.push(RealisationFinding::SubstituteWithoutLevel {
                view: view_name.to_string(),
                realisation: realisation.name().clone(),
            });
        }
    }
    let levels = decl
        .realisations
        .iter()
        .map(|r| (r.name().clone(), level_without_toggles(r, view_realisations)))
        .collect();
    (findings, levels)
}

/// The option a toggle holds: the URL's value when it names one of the
/// toggle's options, else the toggle's default. `None` at the reserved
/// `off` or when there is no default.
pub fn active_option<'a>(toggle: &'a Toggle, url_value: Option<&str>) -> Option<&'a ToggleOption> {
    let name = url_value
        .filter(|value| toggle.options.iter().any(|o| o.name == *value))
        .or(toggle.default.as_deref())
        .unwrap_or(RESERVED_OPTION);
    if name == RESERVED_OPTION {
        return None;
    }
    toggle.options.iter().find(|o| o.name == name)
}

/// The realisations bound by more than one toggle, each with the names of
/// those toggles in declaration order.
pub fn toggle_overlaps(toggles: &[Toggle]) -> Vec<(RealisationName, Vec<String>)> {
    let mut binders: BTreeMap<&RealisationName, Vec<String>> = BTreeMap::new();
    for toggle in toggles {
        let bound: BTreeSet<&RealisationName> = toggle.options.iter().flat_map(|o| o.levels.keys()).collect();
        for name in bound {
            binders.entry(name).or_default().push(toggle.name.clone());
        }
    }
    binders
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .map(|(name, names)| (name.clone(), names))
        .collect()
}

/// What makes two places the same place.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PlaceIdentity {
    Value { element: String, attribute: String },
    Pair { element: String, forms: BTreeSet<String> },
    Optional { element: String },
}

fn place_identity(place: &Place) -> PlaceIdentity {
    let element = place.element().as_str().to_string();
    match place.kind() {
        PlaceKind::Value { attribute } => PlaceIdentity::Value { element, attribute: attribute.as_str().to_string() },
        PlaceKind::Pair { forms } => PlaceIdentity::Pair {
            element,
            forms: forms.iter().map(|f| f.as_str().to_string()).collect(),
        },
        PlaceKind::Optional => PlaceIdentity::Optional { element },
    }
}

/// A place as written in a message: `w/@norm`, `choice/sic|corr`, `del`.
pub(crate) fn describe_place(place: &Place) -> String {
    let element = place.element().as_str();
    match place.kind() {
        PlaceKind::Value { attribute } => format!("{element}/@{}", attribute.as_str()),
        PlaceKind::Pair { forms } => {
            let forms: Vec<&str> = forms.iter().map(|f| f.as_str()).collect();
            format!("{element}/{}", forms.join("|"))
        }
        PlaceKind::Optional => element.to_string(),
    }
}

/// A realisation after analysis: duplicate places dropped, the project level
/// resolved.
#[derive(Debug, Clone)]
pub struct AnalysedRealisation {
    name: RealisationName,
    places: Vec<Place>,
    level: Option<LevelSelector>,
    diplomatic: Vec<LevelName>,
}

impl AnalysedRealisation {
    pub fn name(&self) -> &RealisationName {
        &self.name
    }

    pub fn places(&self) -> &[Place] {
        &self.places
    }

    /// The project's chosen level; `None` when absent or unknown.
    pub fn level(&self) -> Option<&LevelSelector> {
        self.level.as_ref()
    }

    /// The levels diplomatic search finds.
    pub fn diplomatic(&self) -> &[LevelName] {
        &self.diplomatic
    }

    /// Whether diplomatic search finds the level `name`.
    pub fn finds(&self, name: &str) -> bool {
        self.diplomatic.iter().any(|l| l.as_str() == name)
    }
}

const TEI_DEFAULT: &str = include_str!("../../resources/realisation-tei-default.toml");

/// The declaration search indexes a project that declares no realisations:
/// the TEI elements that carry alternative or optional forms.
pub fn tei_default_declaration() -> &'static [Realisation] {
    #[derive(serde::Deserialize)]
    struct Doc {
        realisation: Vec<Realisation>,
    }
    static PARSED: OnceLock<Vec<Realisation>> = OnceLock::new();
    PARSED.get_or_init(|| {
        toml::from_str::<Doc>(TEI_DEFAULT)
            .expect("embedded resources/realisation-tei-default.toml must parse")
            .realisation
    })
}

/// A realisation list analysed, with what was found wanting.
#[derive(Debug, Clone, Default)]
pub struct Declaration {
    pub realisations: Vec<AnalysedRealisation>,
    pub findings: Vec<RealisationFinding>,
    /// The elements the places name, read once.
    elements: OnceLock<DeclaredElements>,
}

/// The elements a declaration's places name.
#[derive(Debug, Clone, Default)]
pub struct DeclaredElements {
    /// The elements that host a place.
    pub hosts: HashSet<String>,
    /// The hosts and the forms of the pair places.
    pub named: HashSet<String>,
}

impl Declaration {
    pub fn get(&self, name: &RealisationName) -> Option<&AnalysedRealisation> {
        self.realisations.iter().find(|r| &r.name == name)
    }

    /// The elements the places name, as the element hosting a place or as one of its forms.
    pub fn elements(&self) -> &DeclaredElements {
        self.elements.get_or_init(|| {
            let mut elements = DeclaredElements::default();
            for place in self.realisations.iter().flat_map(|r| r.places()) {
                elements.hosts.insert(place.element().as_str().to_string());
                if let PlaceKind::Pair { forms } = place.kind() {
                    elements.named.extend(forms.iter().map(|f| f.as_str().to_string()));
                }
            }
            elements.named.extend(elements.hosts.iter().cloned());
            elements
        })
    }
}

/// Analyse a realisation list. Names are assumed unique (see [`validate`]).
pub fn analyse(list: &[Realisation]) -> Declaration {
    let mut findings = Vec::new();
    let mut seen: Vec<(PlaceIdentity, RealisationName)> = Vec::new();
    let mut realisations = Vec::new();

    for r in list {
        let mut places: Vec<Place> = Vec::new();
        for place in r.places() {
            let id = place_identity(place);
            if let Some((_, kept)) = seen.iter().find(|(seen_id, _)| seen_id == &id) {
                findings.push(RealisationFinding::DuplicatePlace {
                    kept: kept.clone(),
                    dropped: r.name().clone(),
                    place: describe_place(place),
                });
            } else {
                seen.push((id, r.name().clone()));
                places.push(place.clone());
            }
        }

        let levels = union_levels(&places);

        let per_place: Vec<(String, Vec<LevelName>)> =
            places.iter().map(|p| (describe_place(p), place_levels(p))).collect();
        let first_set: Option<BTreeSet<&str>> =
            per_place.first().map(|(_, ls)| ls.iter().map(|l| l.as_str()).collect());
        let mixed = per_place
            .iter()
            .any(|(_, ls)| Some(ls.iter().map(|l| l.as_str()).collect::<BTreeSet<_>>()) != first_set);
        if mixed {
            findings.push(RealisationFinding::MixedLevelSets { realisation: r.name().clone(), places: per_place });
        }

        let level = match r.level() {
            Some(LevelSelector::Named(name)) if !levels.contains(name) => {
                findings.push(RealisationFinding::UnknownProjectLevel {
                    realisation: r.name().clone(),
                    level: name.clone(),
                });
                None
            }
            other => other.cloned(),
        };

        if let Some(search) = r.search() {
            for l in search.diplomatic().iter().filter(|l| !levels.contains(l)) {
                findings.push(RealisationFinding::UnknownDiplomaticLevel {
                    realisation: r.name().clone(),
                    level: l.clone(),
                });
            }
        }
        let diplomatic = diplomatic_for(&places, &levels, r.search());
        realisations.push(AnalysedRealisation { name: r.name().clone(), places, level, diplomatic });
    }

    Declaration { realisations, findings, elements: OnceLock::new() }
}

/// A place found for an element, by realisation name.
#[derive(Debug, Clone, Copy)]
pub struct PlaceMatch<'a> {
    pub realisation: &'a RealisationName,
    pub place: &'a Place,
}

/// The parent of an element: its name and the names of its element children.
#[derive(Debug, Clone, Copy)]
pub struct Parent<'a> {
    pub element: &'a str,
    pub children: &'a [&'a str],
}

fn all_places(decl: &Declaration) -> impl Iterator<Item = PlaceMatch<'_>> {
    decl.realisations
        .iter()
        .flat_map(|r| r.places.iter().map(move |place| PlaceMatch { realisation: &r.name, place }))
}

/// The pair places a parent hosts: those whose forms are all among its children. Built once per
/// parent, it answers for each child in time independent of the parent's child count.
#[derive(Debug, Clone, Default)]
pub struct ParentForms<'a> {
    pairs: Vec<PlaceMatch<'a>>,
}

impl<'a> ParentForms<'a> {
    pub fn of(decl: &'a Declaration, parent: Parent<'_>) -> Self {
        let pairs = all_places(decl)
            .filter(|m| match m.place.kind() {
                PlaceKind::Pair { forms } => {
                    m.place.element().as_str() == parent.element
                        && forms.iter().all(|f| parent.children.contains(&f.as_str()))
                }
                _ => false,
            })
            .collect();
        Self { pairs }
    }

    /// The pair place of which `child` is a form.
    pub fn form_of(&self, child: &str) -> Option<PlaceMatch<'a>> {
        self.pairs
            .iter()
            .find(|m| matches!(m.place.kind(), PlaceKind::Pair { forms } if forms.iter().any(|f| f.as_str() == child)))
            .copied()
    }
}

/// The pair place on `parent` of which `child` is a form: the parent has all
/// of the place's forms among its children, and `child` is one of them.
pub fn form_of<'a>(decl: &'a Declaration, parent: Parent<'_>, child: &str) -> Option<PlaceMatch<'a>> {
    ParentForms::of(decl, parent).form_of(child)
}

/// The places an element hosts, pair places before value places before the
/// optional place. A pair place matches when all its forms are among
/// `children`. An element that is a form of its parent's pair place hosts no
/// optional place.
pub fn places_of<'a>(
    decl: &'a Declaration,
    element: &str,
    children: &[&str],
    parent: Option<&ParentForms<'_>>,
) -> Vec<PlaceMatch<'a>> {
    let is_form = parent.is_some_and(|p| p.form_of(element).is_some());
    let on_element = |m: &PlaceMatch<'_>| m.place.element().as_str() == element;
    let mut found: Vec<PlaceMatch<'a>> = Vec::new();
    found.extend(all_places(decl).filter(on_element).filter(|m| match m.place.kind() {
        PlaceKind::Pair { forms } => forms.iter().all(|f| children.contains(&f.as_str())),
        _ => false,
    }));
    found.extend(
        all_places(decl)
            .filter(on_element)
            .filter(|m| matches!(m.place.kind(), PlaceKind::Value { .. })),
    );
    if !is_form {
        found.extend(
            all_places(decl)
                .filter(on_element)
                .filter(|m| matches!(m.place.kind(), PlaceKind::Optional)),
        );
    }
    found
}

/// The place an element hosts, first pair, else optional.
#[derive(Debug, Clone, Copy, Default)]
pub enum Host<'a> {
    #[default]
    Plain,
    Pair {
        forms: &'a [XmlName],
        realisation: &'a AnalysedRealisation,
        /// How many of the forms diplomatic search finds the element has.
        found: usize,
        /// How many of the others.
        others: usize,
    },
    /// The element's content is present or absent; `found` says whether diplomatic search finds
    /// it.
    Optional { found: bool },
}

/// The value place an element hosts: the attribute that stands for its content, and where each
/// goes.
#[derive(Debug, Clone, Copy)]
pub struct ValueHost<'a> {
    pub attribute: &'a str,
    pub route: ValueRoute,
}

/// How the declaration places one element.
#[derive(Debug, Clone, Copy, Default)]
pub struct Route<'a> {
    pub host: Host<'a>,
    /// The first value place whose attribute the element carries.
    pub value: Option<ValueHost<'a>>,
}

/// How `decl` places `element`, whose element children are named `children` and which carries the
/// attributes `carries` says; `parent` is its parent's forms, when it matters whether the element
/// is a form of it.
pub fn route_of<'a>(
    decl: &'a Declaration,
    element: &str,
    children: &[&str],
    parent: Option<&ParentForms<'_>>,
    carries: impl Fn(&str) -> bool,
) -> Route<'a> {
    let mut route = Route::default();
    if !decl.elements().hosts.contains(element) {
        return route;
    }
    let mut hosted = false;
    for m in places_of(decl, element, children, parent) {
        let Some(r) = decl.get(m.realisation) else {
            continue;
        };
        match m.place.kind() {
            PlaceKind::Pair { forms } if !hosted => {
                let present = children.iter().filter(|c| forms.iter().any(|f| f.as_str() == **c));
                let (found, others) = present.fold((0, 0), |(found, others), c| {
                    if r.finds(c) {
                        (found + 1, others)
                    } else {
                        (found, others + 1)
                    }
                });
                route.host = Host::Pair { forms, realisation: r, found, others };
                hosted = true;
            }
            PlaceKind::Optional if !hosted => {
                route.host = Host::Optional { found: r.finds(element) };
                hosted = true;
            }
            PlaceKind::Value { attribute } if route.value.is_none() && carries(attribute.as_str()) => {
                route.value = Some(ValueHost {
                    attribute: attribute.as_str(),
                    route: value_route(r.finds(TEXT_LEVEL), r.finds(attribute.as_str())),
                });
            }
            _ => {}
        }
    }
    route
}

/// Why the selected levels do not display an element as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hiding {
    /// The element is a form of its parent's pair place, and the selected level is another form
    /// of it: the parent is the place element.
    Form,
    /// The element is an optional place at level `none`: it is its own place element.
    Itself,
}

/// Whether the selected levels leave `element`, with its element `children` and `parent`'s forms,
/// out of what the page displays as text, and why. A form child whose level is selected and differs
/// from the element hides ([`Hiding::Form`], which names the outer host, over [`Hiding::Itself`]);
/// so does an optional place at level `none`. A value place contributes nothing.
pub fn hiding(
    decl: &Declaration,
    selected: &SelectedLevels,
    element: &str,
    children: &[&str],
    parent: Option<&ParentForms<'_>>,
) -> Option<Hiding> {
    if let Some(found) = parent.and_then(|p| p.form_of(element)) {
        let shows_other = selected
            .level_of(found.realisation)
            .is_some_and(|level| place_levels(found.place).contains(level) && level.as_str() != element);
        if shows_other {
            return Some(Hiding::Form);
        }
    }
    let optional_off = places_of(decl, element, children, parent).iter().any(|found| {
        matches!(found.place.kind(), PlaceKind::Optional)
            && selected
                .level_of(found.realisation)
                .is_some_and(|level| level.as_str() == NONE_LEVEL)
    });
    optional_off.then_some(Hiding::Itself)
}

fn found_by_diplomatic(place: &Place, level: &str) -> bool {
    match place.kind() {
        PlaceKind::Value { attribute } => {
            let orig = attribute.as_str() == "orig";
            if level == TEXT_LEVEL {
                !orig
            } else {
                orig && level == "orig"
            }
        }
        PlaceKind::Pair { .. } => !EDITORIAL_FORMS.contains(&level),
        PlaceKind::Optional => level == NONE_LEVEL || !EDITORIAL_FORMS.contains(&level),
    }
}

fn diplomatic_for(places: &[Place], levels: &[LevelName], search: Option<&RealisationSearch>) -> Vec<LevelName> {
    if let Some(search) = search {
        return search.diplomatic().iter().filter(|l| levels.contains(l)).cloned().collect();
    }
    levels
        .iter()
        .filter(|l| {
            places
                .iter()
                .any(|p| place_levels(p).contains(l) && found_by_diplomatic(p, l.as_str()))
        })
        .cloned()
        .collect()
}

/// Where the search strings put what a place gives, from which levels diplomatic search finds. The
/// search walker and the snippets route through these functions alone.
///
/// The sequences the form of a pair place enters: `found` is whether diplomatic search finds the
/// form, `others` whether the place has a form it does not find. A form it finds enters the source
/// sequence, and the normalised one too unless another form stands for it there.
pub fn form_target(found: bool, others: bool) -> Target {
    match (found, others) {
        (true, false) => Target::Both,
        (true, true) => Target::SourceOnly,
        (false, _) => Target::NormalizedOnly,
    }
}

/// The sequences the content of an optional place enters: both where diplomatic search finds the
/// element's level, else the normalised one only.
pub fn optional_target(found: bool) -> Target {
    if found {
        Target::Both
    } else {
        Target::NormalizedOnly
    }
}

/// The sequences the text inside a region read as `inner` enters within one read as `outer`;
/// `None` when no sequence reads it.
pub fn meet(outer: Target, inner: Target) -> Option<Target> {
    match (outer, inner) {
        (Target::Both, t) | (t, Target::Both) => Some(t),
        (a, b) if a == b => Some(a),
        _ => None,
    }
}

/// Where the content of an element and the value of the attribute of its value place go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueRoute {
    pub content: Target,
    /// `None`: the value enters no sequence.
    pub value: Option<Target>,
}

/// What a sequence holds of an element with a value place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueShows {
    /// The element's content.
    Content,
    /// The attribute's value in place of the content.
    Value,
    /// Neither.
    Nothing,
}

/// The route of a value place, from whether diplomatic search finds the `text` level and whether it
/// finds the attribute's level. The content enters the source sequence where diplomatic search
/// finds it, else the normalised one; the value enters the sequences the content does not, and
/// both where the content is found and the value too.
pub fn value_route(text_found: bool, value_found: bool) -> ValueRoute {
    ValueRoute {
        content: if text_found {
            Target::SourceOnly
        } else {
            Target::NormalizedOnly
        },
        value: match (text_found, value_found) {
            (true, true) => Some(Target::Both),
            (true, false) => Some(Target::NormalizedOnly),
            (false, true) => Some(Target::SourceOnly),
            (false, false) => None,
        },
    }
}

impl ValueRoute {
    /// What `sequence` holds of the element. Where the content and the value both enter it, the
    /// value's tokens stand on the content's text: the content.
    pub fn shows(self, sequence: Sequence) -> ValueShows {
        if self.content.reads(sequence) {
            ValueShows::Content
        } else if self.value.is_some_and(|t| t.reads(sequence)) {
            ValueShows::Value
        } else {
            ValueShows::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_form_target_found_form_with_another_form_stands_for_it_in_the_normalised_sequence() {
        assert_eq!(form_target(true, false), Target::Both);
        assert_eq!(form_target(true, true), Target::SourceOnly);
        assert_eq!(form_target(false, true), Target::NormalizedOnly);
    }

    #[test]
    fn test_meet_of_disjoint_sequences_is_none() {
        assert_eq!(meet(Target::Both, Target::SourceOnly), Some(Target::SourceOnly));
        assert_eq!(meet(Target::NormalizedOnly, Target::Both), Some(Target::NormalizedOnly));
        assert_eq!(meet(Target::SourceOnly, Target::NormalizedOnly), None);
    }

    #[test]
    fn test_value_route_shows_each_sequence_the_content_or_the_value() {
        use Sequence::{Normalized, Source};
        // (text found, value found, shown in the source sequence, shown in the normalised one)
        let cases = [
            (true, false, ValueShows::Content, ValueShows::Value),
            (true, true, ValueShows::Content, ValueShows::Value),
            (false, true, ValueShows::Value, ValueShows::Content),
            (false, false, ValueShows::Nothing, ValueShows::Content),
        ];
        for (text, value, source, normalised) in cases {
            let route = value_route(text, value);
            assert_eq!(route.shows(Source), source, "text {text}, value {value}");
            assert_eq!(route.shows(Normalized), normalised, "text {text}, value {value}");
        }
    }

    #[derive(serde::Deserialize)]
    struct Doc {
        realisation: Vec<Realisation>,
    }

    fn parse(text: &str) -> Vec<Realisation> {
        toml::from_str::<Doc>(text).unwrap().realisation
    }

    fn one(name: &str, places: &str) -> String {
        format!("[[realisation]]\nname = {name:?}\nplaces = [ {places} ]\n")
    }

    fn names(levels: &[LevelName]) -> Vec<&str> {
        levels.iter().map(|l| l.as_str()).collect()
    }

    const SPELLING: &str = r#"{ element = "w", attribute = "norm" }, { element = "pc", attribute = "norm" }"#;
    const CORRECTIONS: &str = r#"{ element = "choice", forms = ["sic", "corr"] }"#;
    const ABBREVIATIONS: &str = r#"{ element = "choice", forms = ["abbr", "expan"] }"#;
    const SUBST: &str = r#"{ element = "subst", forms = ["del", "add"] }"#;
    const DELETIONS: &str = r#"{ element = "del", optional = true }"#;

    #[test]
    fn test_tei_default_declaration_finds_witness_forms_only() {
        let list = tei_default_declaration();
        assert!(validate(list).is_ok());
        let decl = analyse(list);
        assert!(decl.findings.is_empty());
        let finds = |realisation: &str, level: &str| {
            decl.realisations
                .iter()
                .find(|r| r.name().as_str() == realisation)
                .is_some_and(|r| r.finds(level))
        };
        assert!(finds("corrections", "sic") && !finds("corrections", "corr"));
        assert!(finds("abbreviations", "abbr") && !finds("abbreviations", "expan"));
        assert!(finds("regularisation", "orig") && !finds("regularisation", "reg"));
        assert!(finds("substitution", "del") && finds("substitution", "add"));
        assert!(finds("apparatus", "lem") && finds("apparatus", "rdg"));
        assert!(!finds("supplied-text", "supplied") && finds("deletions", "del"));
    }

    #[test]
    fn test_levels_per_place_kind_are_derived() {
        let cases = [
            (r#"{ element = "w", attribute = "norm" }"#, vec!["text", "norm"]),
            (r#"{ element = "choice", forms = ["sic", "corr"] }"#, vec!["sic", "corr"]),
            (r#"{ element = "choice", forms = ["c", "b", "a"] }"#, vec!["c", "b", "a"]),
            (r#"{ element = "supplied", optional = true }"#, vec!["supplied", "none"]),
        ];
        for (place, expected) in cases {
            let list = parse(&one("x", place));
            assert_eq!(names(&realisation_levels(&list[0])), expected, "{place}");
        }
    }

    #[test]
    fn test_levels_of_two_attribute_places_are_united() {
        let list = parse(&one("spelling", SPELLING));
        assert_eq!(names(&realisation_levels(&list[0])), ["text", "norm"]);
    }

    #[test]
    fn test_place_identity_ignores_form_order_only_for_pairs() {
        let list = parse(&one(
            "x",
            r#"{ element = "c", forms = ["a", "b"] }, { element = "c", forms = ["b", "a"] },
               { element = "c", attribute = "a" }, { element = "d", optional = true }"#,
        ));
        let ids: Vec<PlaceIdentity> = list[0].places().iter().map(place_identity).collect();
        assert_eq!(ids[0], ids[1]);
        assert_ne!(ids[0], ids[2]);
        assert_ne!(ids[2], ids[3]);
    }

    #[test]
    fn test_pair_places_on_one_element_match_by_their_forms() {
        let text = format!("{}{}", one("corrections", CORRECTIONS), one("abbreviations", ABBREVIATIONS));
        let decl = analyse(&parse(&text));
        let cases = [
            (vec!["sic", "corr"], vec!["corrections"]),
            (vec!["abbr", "expan"], vec!["abbreviations"]),
            (vec!["abbr", "expan", "sic", "corr"], vec!["corrections", "abbreviations"]),
            (vec!["sic"], vec![]),
            (vec!["foo"], vec![]),
        ];
        for (children, expected) in cases {
            let got: Vec<&str> = places_of(&decl, "choice", &children, None)
                .iter()
                .map(|m| m.realisation.as_str())
                .collect();
            assert_eq!(got, expected, "{children:?}");
        }
    }

    #[test]
    fn test_child_form_of_pair_goes_to_pair_not_optional() {
        let text = format!("{}{}", one("substitution", SUBST), one("deletions", DELETIONS));
        let decl = analyse(&parse(&text));
        let parent = Parent { element: "subst", children: &["del", "add"] };

        let owner = form_of(&decl, parent, "del").unwrap();
        assert_eq!(owner.realisation.as_str(), "substitution");
        assert!(places_of(&decl, "del", &[], Some(&ParentForms::of(&decl, parent))).is_empty());

        let standalone = places_of(&decl, "del", &[], None);
        assert_eq!(standalone.len(), 1);
        assert_eq!(standalone[0].realisation.as_str(), "deletions");

        let other = Parent { element: "p", children: &["del"] };
        assert!(form_of(&decl, other, "del").is_none());
        assert_eq!(places_of(&decl, "del", &[], Some(&ParentForms::of(&decl, other))).len(), 1);
    }

    #[test]
    fn test_duplicate_place_keeps_first_and_records_finding() {
        let text = format!(
            "{}{}",
            one("a", r#"{ element = "c", forms = ["x", "y"] }"#),
            one("b", r#"{ element = "c", forms = ["y", "x"] }"#)
        );
        let decl = analyse(&parse(&text));
        assert_eq!(decl.realisations[0].places().len(), 1);
        assert!(decl.realisations[1].places().is_empty());
        assert_eq!(
            decl.findings,
            vec![RealisationFinding::DuplicatePlace {
                kept: decl.realisations[0].name().clone(),
                dropped: decl.realisations[1].name().clone(),
                place: "c/y|x".to_string(),
            }]
        );
    }

    #[test]
    fn test_unknown_project_level_is_a_finding_and_ignored() {
        let text = format!("{}level = \"nope\"\n", one("x", CORRECTIONS));
        let decl = analyse(&parse(&text));
        assert!(decl.realisations[0].level().is_none());
        assert!(
            matches!(&decl.findings[..], [RealisationFinding::UnknownProjectLevel { level, .. }] if level.as_str() == "nope")
        );

        for known in ["corr", "all"] {
            let text = format!("{}level = \"{known}\"\n", one("x", CORRECTIONS));
            let decl = analyse(&parse(&text));
            assert!(decl.realisations[0].level().is_some(), "{known}");
            assert!(decl.findings.is_empty(), "{known}");
        }
    }

    #[test]
    fn test_mixed_level_sets_are_a_finding() {
        let mixed = analyse(&parse(&one(
            "x",
            r#"{ element = "w", attribute = "norm" }, { element = "del", optional = true }"#,
        )));
        match &mixed.findings[..] {
            [RealisationFinding::MixedLevelSets { places, .. }] => {
                assert_eq!(places.len(), 2);
                assert_eq!(places[0].0, "w/@norm");
            }
            other => panic!("{other:?}"),
        }
        assert!(analyse(&parse(&one("x", SPELLING))).findings.is_empty());
    }

    #[test]
    fn test_validate_refuses_repeated_names_once_each() {
        let both = format!("{}{}{}", one("a", SPELLING), one("a", SPELLING), one("a", SPELLING));
        let problems = validate(&parse(&both)).unwrap_err();
        assert_eq!(problems.len(), 1);
        assert!(problems[0].to_string().contains("\"a\""));
        assert!(validate(&parse(&format!("{}{}", one("a", SPELLING), one("b", DELETIONS)))).is_ok());
    }

    #[test]
    fn test_diplomatic_default_per_level() {
        let cases: [(&str, Vec<&str>); 14] = [
            (r#"{ element = "w", attribute = "norm" }"#, vec!["text"]),
            (r#"{ element = "w", attribute = "value" }"#, vec!["text"]),
            (r#"{ element = "w", attribute = "orig" }"#, vec!["orig"]),
            (r#"{ element = "choice", forms = ["sic", "corr"] }"#, vec!["sic"]),
            (r#"{ element = "choice", forms = ["orig", "reg"] }"#, vec!["orig"]),
            (r#"{ element = "choice", forms = ["abbr", "expan"] }"#, vec!["abbr"]),
            (r#"{ element = "choice", forms = ["am", "ex"] }"#, vec!["am"]),
            (r#"{ element = "subst", forms = ["del", "add"] }"#, vec!["del", "add"]),
            (r#"{ element = "app", forms = ["lem", "rdg"] }"#, vec!["lem", "rdg"]),
            (
                r#"{ element = "c", forms = ["me:facs", "me:dipl", "me:norm"] }"#,
                vec!["me:facs", "me:dipl"],
            ),
            (r#"{ element = "c", forms = ["surplus", "supplied"] }"#, vec!["surplus"]),
            (r#"{ element = "c", forms = ["unclear", "other"] }"#, vec!["unclear", "other"]),
            (r#"{ element = "supplied", optional = true }"#, vec!["none"]),
            (r#"{ element = "del", optional = true }"#, vec!["del", "none"]),
        ];
        for (place, expected) in cases {
            let list = parse(&one("x", place));
            let decl = analyse(&list);
            assert_eq!(names(decl.realisations[0].diplomatic()), expected, "{place}");
        }
    }

    #[test]
    fn test_diplomatic_search_setting_replaces_default_for_its_realisation_only() {
        let text = format!(
            "{}search = {{ diplomatic = [\"corr\"] }}\n{}",
            one("corrections", CORRECTIONS),
            one("abbreviations", ABBREVIATIONS)
        );
        let decl = analyse(&parse(&text));
        assert_eq!(names(decl.realisations[0].diplomatic()), ["corr"]);
        assert_eq!(names(decl.realisations[1].diplomatic()), ["abbr"]);
        assert!(decl.findings.is_empty());
    }

    #[test]
    fn test_unknown_diplomatic_level_is_a_finding_and_ignored() {
        let text = format!(
            "{}search = {{ diplomatic = [\"corr\", \"nope\"] }}\n",
            one("corrections", CORRECTIONS)
        );
        let decl = analyse(&parse(&text));
        assert_eq!(names(decl.realisations[0].diplomatic()), ["corr"]);
        assert!(
            matches!(&decl.findings[..], [RealisationFinding::UnknownDiplomaticLevel { level, .. }] if level.as_str() == "nope")
        );
    }

    mod select {
        use super::*;
        use crate::config::realisation::ViewRealisation;

        fn rn(s: &str) -> RealisationName {
            RealisationName::try_from(s.to_string()).unwrap()
        }

        fn sel(s: &str) -> LevelSelector {
            LevelSelector::try_from(s.to_string()).unwrap()
        }

        fn decl() -> Declaration {
            analyse(&parse(
                r#"
[[realisation]]
name = "corrections"
places = [ { element = "choice", forms = ["sic", "corr"] } ]
level = "corr"
[[realisation]]
name = "spelling"
places = [ { element = "w", attribute = "norm" } ]
"#,
            ))
        }

        fn toggle(name: &str, default: Option<&str>, options: &[(&str, &[(&str, &str)])]) -> Toggle {
            Toggle {
                name: name.into(),
                label: name.into(),
                default: default.map(String::from),
                options: options
                    .iter()
                    .map(|(o, binds)| {
                        let mut option = ToggleOption::new(*o, *o);
                        for (r, l) in *binds {
                            option.levels.insert(rn(r), sel(l));
                        }
                        option
                    })
                    .collect(),
            }
        }

        fn view(r: &str, level: &str) -> ViewRealisations {
            ViewRealisations::from([(rn(r), ViewRealisation { level: Some(sel(level)), substitute: false })])
        }

        #[test]
        fn test_view_report_substitute_findings() {
            let on = |level: Option<&str>| {
                ViewRealisations::from([
                    (rn("corrections"), ViewRealisation { level: level.map(sel), substitute: true }),
                    (rn("spelling"), ViewRealisation { level: level.map(sel), substitute: true }),
                ])
            };
            let (found, _) = view_report(&decl(), "v", &on(Some("norm")), None);
            assert_eq!(
                found,
                vec![RealisationFinding::SubstituteOnElementForms { view: "v".into(), realisation: rn("corrections") }]
            );
            let (found, _) = view_report(&decl(), "v", &on(Some("all")), None);
            assert!(found.contains(&RealisationFinding::SubstituteWithoutLevel {
                view: "v".into(),
                realisation: rn("spelling")
            }));
            let (found, _) = view_report(&decl(), "v", &ViewRealisations::new(), None);
            assert!(found.is_empty());
        }

        #[test]
        fn test_view_report_substitute_with_level_only_from_a_toggle_is_not_a_finding() {
            let on = ViewRealisations::from([(rn("spelling"), ViewRealisation { level: None, substitute: true })]);
            let toggles = [toggle("form", Some("norm"), &[("norm", &[("spelling", "norm")])])];
            let (found, _) = view_report(&decl(), "v", &on, Some(&toggles));
            assert!(found.is_empty());
            let unbound = [toggle("form", Some("x"), &[("x", &[("spelling", "all")])])];
            let (found, _) = view_report(&decl(), "v", &on, Some(&unbound));
            assert_eq!(found.len(), 1);
        }

        #[test]
        fn test_reaches_a_form_project_level_without_substitute_is_reachable() {
            assert!(reaches_a_form(&decl(), &ViewRealisations::new(), &[]));
        }

        #[test]
        fn test_reaches_a_form_text_levels_only_is_not_reachable() {
            let list = analyse(&parse(
                r#"
[[realisation]]
name = "spelling"
places = [ { element = "w", attribute = "norm" } ]
level = "text"
"#,
            ));
            assert!(!reaches_a_form(&list, &ViewRealisations::new(), &[]));
            let bound = [toggle("t", Some("a"), &[("a", &[("spelling", "text")])])];
            assert!(!reaches_a_form(&list, &view("spelling", "text"), &bound));
            let form = [toggle("t", Some("a"), &[("a", &[("spelling", "norm")])])];
            assert!(reaches_a_form(&list, &ViewRealisations::new(), &form));
        }

        fn active_options<'a>(held: &[(&'a Toggle, Option<&str>)]) -> Vec<&'a ToggleOption> {
            held.iter().filter_map(|(t, url)| active_option(t, *url)).collect()
        }

        fn opt<'a>(t: &'a Toggle, name: &str) -> &'a ToggleOption {
            t.options.iter().find(|o| o.name == name).unwrap()
        }

        fn level<'a>(s: &'a SelectedLevels, r: &str) -> Option<&'a str> {
            s.level_of(&rn(r)).map(|l| l.as_str())
        }

        #[test]
        fn test_select_levels_project_level_only_selects_project_level() {
            let s = select_levels(&decl(), &ViewRealisations::new(), &[]);
            assert_eq!(level(&s, "corrections"), Some("corr"));
            assert_eq!(level(&s, "spelling"), None);
        }

        #[test]
        fn test_select_levels_view_level_beats_project_level() {
            let s = select_levels(&decl(), &view("corrections", "sic"), &[]);
            assert_eq!(level(&s, "corrections"), Some("sic"));
        }

        #[test]
        fn test_select_levels_toggle_beats_view_and_project() {
            let t = toggle("t", Some("a"), &[("a", &[("corrections", "sic")]), ("b", &[])]);
            let s = select_levels(&decl(), &view("corrections", "corr"), &[opt(&t, "a")]);
            assert_eq!(level(&s, "corrections"), Some("sic"));
        }

        #[test]
        fn test_select_levels_view_all_selects_none() {
            let s = select_levels(&decl(), &view("corrections", "all"), &[]);
            assert_eq!(level(&s, "corrections"), None);
        }

        #[test]
        fn test_select_levels_toggle_all_selects_none_despite_view_level() {
            let t = toggle("t", Some("a"), &[("a", &[("corrections", "all")]), ("b", &[])]);
            let s = select_levels(&decl(), &view("corrections", "sic"), &[opt(&t, "a")]);
            assert_eq!(level(&s, "corrections"), None);
        }

        #[test]
        fn test_select_levels_toggle_off_falls_back_to_view_then_project() {
            let t = toggle("t", None, &[("a", &[("corrections", "sic")])]);
            let s = select_levels(&decl(), &view("spelling", "norm"), &active_options(&[(&t, Some("off"))]));
            assert_eq!(level(&s, "corrections"), Some("corr"));
            assert_eq!(level(&s, "spelling"), Some("norm"));
        }

        #[test]
        fn test_select_levels_two_toggles_bind_one_realisation_first_declared_wins() {
            let t = [
                toggle("one", Some("a"), &[("a", &[("corrections", "sic")]), ("b", &[])]),
                toggle("two", Some("a"), &[("a", &[("corrections", "corr")]), ("b", &[])]),
            ];
            let s = select_levels(&decl(), &ViewRealisations::new(), &[opt(&t[0], "a"), opt(&t[1], "a")]);
            assert_eq!(level(&s, "corrections"), Some("sic"));
        }

        #[test]
        fn test_select_levels_unbound_realisation_keeps_view_level() {
            let t = toggle("t", Some("a"), &[("a", &[("corrections", "sic")]), ("b", &[])]);
            let s = select_levels(&decl(), &view("spelling", "norm"), &[opt(&t, "a")]);
            assert_eq!(level(&s, "spelling"), Some("norm"));
        }

        #[test]
        fn test_select_levels_iterates_in_name_order() {
            let s = select_levels(&decl(), &view("spelling", "norm"), &[]);
            let names: Vec<&str> = s.iter().map(|(r, _)| r.as_str()).collect();
            assert_eq!(names, ["corrections", "spelling"]);
        }

        #[test]
        fn test_active_option_url_value_naming_an_option_wins_over_default() {
            let t = toggle("t", Some("a"), &[("a", &[]), ("b", &[])]);
            assert_eq!(active_option(&t, Some("b")).map(|o| o.name.as_str()), Some("b"));
        }

        #[test]
        fn test_active_option_unknown_url_value_falls_back_to_default() {
            let t = toggle("t", Some("a"), &[("a", &[]), ("b", &[])]);
            assert_eq!(active_option(&t, Some("zzz")).map(|o| o.name.as_str()), Some("a"));
            assert_eq!(active_option(&t, None).map(|o| o.name.as_str()), Some("a"));
        }

        #[test]
        fn test_active_option_off_or_no_default_is_none() {
            let t = toggle("t", None, &[("a", &[])]);
            assert!(active_option(&t, None).is_none());
            assert!(active_option(&t, Some("off")).is_none());
            let defaulted = toggle("t", Some("a"), &[("a", &[])]);
            assert_eq!(active_option(&defaulted, Some("off")).map(|o| o.name.as_str()), Some("a"));
        }

        #[test]
        fn test_toggle_overlaps_two_toggles_binding_one_realisation_are_listed() {
            let t = [
                toggle("one", Some("a"), &[("a", &[("corrections", "sic")]), ("b", &[])]),
                toggle(
                    "two",
                    Some("a"),
                    &[("a", &[("corrections", "corr"), ("spelling", "norm")]), ("b", &[])],
                ),
            ];
            let overlaps = toggle_overlaps(&t);
            assert_eq!(overlaps, vec![(rn("corrections"), vec!["one".to_string(), "two".to_string()])]);
        }
    }
}
