//! The presenter's pages: the page shell, the edition header, the landing, view list and reading
//! pages, the search, finder and unit-list views, and the URLs they write, as Maud.
//! `datei-server` holds their routes, loads what they show and answers with them (ADR-0009).
//! Every URL a page writes starts with the [`Base`] a host nests the router at.

pub mod base;
pub mod finder;
pub mod header_links;
pub mod image_viewers;
pub mod project_root;
pub mod reading_state;
pub mod search;
pub mod search_page;
pub mod search_service;
pub mod search_url;
pub mod theme;
pub mod unit_list;

use std::collections::HashMap;

pub use base::{Base, BaseError};
use maud::{html, Markup, PreEscaped, DOCTYPE};
use project_root::ProjectRoot;
use reading_state::ReadingState;
use shared_datastar::{page_keys, PageKeys, PageTurn};

use crate::chrome_contract::Part;
use crate::ir::toc_read::{LinkTarget, ResolvedEntry, ResolvedKind, ResolvedLink, ResolvedPart, Unresolved};
use crate::ir::ui_labels::UiLabels;
use crate::prefix::{POPOVER_CLOSE_CLASS, POPOVER_HEAD_CLASS, POPOVER_LABEL_CLASS};
use crate::presenter::search_url::encode;
use crate::viewer::carried_query::{CarriedQuery, Panel, PanelSet, GROUP_FILTER_PARAM};
use crate::viewer::focus::{href_with, FOCUS_PARAM};
use crate::viewer::slot_toggles::{popover_buttons, slot_toggles_form};
use crate::viewer::toc_filter::{narrow_outline, outline_parents, Narrowed, TocFilter};
use crate::viewer::toggle_controls::with_toggle_state;
use crate::viewer::{render_font_head, PanelTable};

/// A view listed on a project page: its slug (URL segment) and display label.
pub struct ListedView {
    pub slug: String,
    pub label: String,
    /// Set when the view is listed despite having nothing readable —
    /// a `file_driven` view whose driving file declared windows that
    /// no pointer resolves. Listing it faulted keeps the failure in
    /// front of whoever can fix it; omitting it reads as "deliberately
    /// not published".
    pub fault: Option<String>,
}

/// One rendered chunk of a view, plus everything the reading page needs to
/// frame it: the ordered chunk labels, the current position, and the
/// project's adopted web-font families. All owned so the handler can move
/// it out of a read closure.
pub struct ViewPage {
    pub body_html: String,
    pub labels: Vec<String>,
    pub fonts: Vec<String>,
    /// The reading state the request carries (highlight, hidden columns
    /// and slots, the panel), canonical for the view, and the unit shown;
    /// the chrome's links and forms are written from it so the reader's
    /// selection survives. The highlight is carried on the prev/next links
    /// because no script does: dropping it there would make a shared
    /// highlight URL work for exactly one page view.
    pub state: ReadingState,
    /// The reader's column control, pre-escaped HTML; `None` when the view
    /// configures no label or lists no witnesses.
    pub column_control: Option<Markup>,
    /// One form per reader toggle of the view; `None` when it defines none.
    pub toggle_controls: Option<Markup>,
    /// The project's TOC, resolved against the views as they stand.
    /// Empty when the project declares none.
    pub toc: Vec<ResolvedEntry>,
    /// The panel's name, when the view has a navigation panel (a panel
    /// TOC or `panel.table`): the label of its button in the panel switch.
    pub toc_name: Option<String>,
    /// The painted table filling the navigation panel (`panel.table`);
    /// `toc` is then empty.
    pub panel_table: Option<PanelTable>,
    /// The navigation panel's fast filter, when the view gives it one
    /// (`panel.filter_label`).
    pub panel_filter: Option<PanelFilter>,
    /// The panels the view has.
    pub panels: PanelSet,
    /// The windows either side of it, so prev/next address by the same
    /// declared id a TOC entry does rather than by position.
    pub prev_window_id: Option<String>,
    pub next_window_id: Option<String>,
    /// The label of the view's unit filter, when it has one.
    pub unit_select_label: Option<String>,
    /// Whether the unit navigation's Prev, unit and Next show:
    /// `view.unit_nav`.
    pub unit_nav: crate::ir::view_config::UnitNav,
    /// The reading page's `h1`: `view.heading`, else the view's label.
    pub heading: String,
    /// How wide the edition is set: `view.page_width`.
    pub page_width: crate::ir::view_config::PageWidth,
    /// The view's finder label, when it has a finder.
    pub finder_label: Option<String>,
    /// The view's image viewers on this unit's screen; the screen loads the
    /// viewer's script only when it shows one.
    pub viewers: crate::viewer::iiif_image_viewer::UnitViewers,
}

/// The navigation panel's fast filter: an input that narrows the panel's
/// entries by typed text.
pub struct PanelFilter {
    /// The input's accessible name and placeholder (`panel.filter_label`).
    pub label: String,
    /// The term the request narrows by (`toc-q`); `None` when it sets none.
    pub filter: Option<TocFilter>,
}

/// Page shell: DOCTYPE + head (cascade layer order, chrome stylesheet link,
/// Datastar client) + body. The body carries the `.chrome` class that every
/// presenter-chrome CSS rule is scoped under, so chrome styling never reaches
/// edition content composed inside. All presenter pages compose through this.
fn page_shell(root: &ProjectRoot, theme: Option<&theme::LoadedTheme>, title: &str, body: Markup) -> Markup {
    let no_head_extra = html! {};
    page_shell_with_head(root, theme, title, None, no_head_extra, body)
}

/// Like [`page_shell`], with the view's stylesheet (`view_css`, an
/// already-encoded URL: it is embedded in CSS unescaped) imported into the
/// edition's layer.
///
/// `<head>` opens with an inline `<style>` that declares the layers before
/// any stylesheet, so every layered rule finds its layer declared, and
/// imports the view's stylesheet. Then come `head_extra` (the reading
/// page's adopted fonts, and the image viewer's script where it shows one),
/// the chrome stylesheet, and the theme's stylesheets.
fn page_shell_with_head(
    root: &ProjectRoot,
    theme: Option<&theme::LoadedTheme>,
    title: &str,
    view_css: Option<&str>,
    head_extra: Markup,
    body: Markup,
) -> Markup {
    let mut prelude = format!("@layer {};", LAYERS.join(", "));
    if let Some(href) = view_css {
        prelude.push_str(&format!("\n@import url(\"{href}\") layer({EDITION_LAYER});"));
    }
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                @if root.is_hidden() {
                    meta name="robots" content="noindex, nofollow";
                }
                title { (title) }
                style { (PreEscaped(prelude)) }
                (head_extra)
                link rel="stylesheet" href=(format!("{}/style.css", root.base().statics()));
                // A project's theme, after the chrome it overrides.
                @if let Some(theme) = theme {
                    @for href in &theme.stylesheets {
                        link rel="stylesheet" href=(href);
                    }
                }
                script type="module" src=(format!("{}/datastar.js", root.base().statics())) {}
            }
            body.chrome { (body) }
        }
    }
}

/// The edition a page belongs to, as its header names it.
pub struct Edition<'a> {
    pub root: &'a ProjectRoot,
    pub title: &'a str,
    /// Its header's links, in order.
    pub links: Vec<header_links::HeaderLink>,
    /// Its chrome theme, when it has one.
    pub theme: Option<&'a theme::LoadedTheme>,
    /// The words of its controls.
    pub labels: &'a UiLabels,
}

/// Where in an edition a page is, for the header to mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Here<'a> {
    Elsewhere,
    Search,
    /// A reading page of a view: the view's name.
    View(&'a str),
}

/// Where a page's one `h1` is set.
pub enum PageHeading {
    /// In the edition header, after the edition's title.
    InHeader(Markup),
    /// In `main`, written by the page itself.
    InMain,
}

/// The header of every page of an edition: the edition's title, linking to
/// its start, then its header links, the one the page is in marked current.
/// A reading page of a view with a view-scoped search passes it, and its
/// form and results popover follow the links. The page's heading is its
/// one `h1`: in the header, or, for the landing and the view list, in
/// `main`, as `heading` says.
fn edition_header(
    edition: &Edition<'_>,
    here: Here<'_>,
    heading: PageHeading,
    scoped: Option<ScopedSearch<'_>>,
) -> Markup {
    let current = |is: bool| is.then_some("page");
    html! {
        header.site-header data-datei-part=(part_attr(&[Part::Header])) {
            // With a home page the logo links to it, named for the edition;
            // without one it stands beside the title, which links to the
            // edition's start.
            @if let Some(theme) = edition.theme.filter(|theme| theme.has_logo()) {
                @if let Some(home) = &theme.home_url {
                    a.site-logo data-datei-part=(part_attr(&[Part::HeaderLogo])) href=(home) {
                        img src=(edition.root.logo()) alt=(edition.title);
                    }
                } @else {
                    span.site-logo data-datei-part=(part_attr(&[Part::HeaderLogo])) {
                        img src=(edition.root.logo()) alt="";
                    }
                }
            }
            a   .site-title
                data-datei-part=(part_attr(&[Part::HeaderTitle]))
                href=(edition.root.project())
            { (edition.title) }
            @if let PageHeading::InHeader(heading) = heading {
                h1.site-heading data-datei-part=(part_attr(&[Part::HeaderHeading])) { (heading) }
            }
            // An open popover stays above the page: close it past the 800px narrow edge.
            @if !edition.links.is_empty() {
                button
                    .site-menu
                    data-datei-part=(part_attr(&[Part::HeaderMenu]))
                    type="button"
                    popovertarget="datei-site-nav"
                { "Menu" }
                nav #datei-site-nav
                    .site-nav
                    data-datei-part=(part_attr(&[Part::HeaderNav]))
                    aria-label="Edition"
                    popover
                    "data-on:resize__window__throttle.100ms"="!matchMedia('(max-width: 800px)').matches && el.matches(':popover-open') && el.hidePopover()"
                {
                    @for link in &edition.links {
                        a   data-datei-part=(part_attr(&[Part::HeaderNavLink]))
                            href=(link.href)
                            aria-current=[current(link.marks(here))]
                        { (link.label) }
                    }
                }
            }
            @if let Some(scoped) = scoped {
                // The id is prefixed: the edition body carries the
                // source's `xml:id`s.
                @let popover = format!("{}/popover", edition.root.search());
                form
                    .scoped-search
                    data-datei-part=(part_attr(&[Part::HeaderSearch]))
                    role="search"
                    method="get"
                    action=(edition.root.search())
                    novalidate
                    data-indicator:_busy
                    data-on:submit=(scoped_submit(&popover))
                {
                    label.sr-only for="scoped-search-q" { (scoped.config.label) }
                    input #scoped-search-q name="q" type="search";
                    button
                        .scoped-search-help
                        type="button"
                        popovertarget=(search::help::SCOPED_HELP_ID)
                        aria-label="Search help"
                    { "?" }
                    // Normalized; typo tolerance stays off, its default.
                    // The reader does not choose.
                    input type="hidden" name="form" value="norm";
                    input type="hidden" name="scope" value=(scoped.view);
                    @for (name, value) in &scoped.carried {
                        input type="hidden" name=(name) value=(value);
                    }
                }
                ({
                    search::help::scoped_help_popover(
                        &search::help::ScopedHelp {
                            view: scoped.view_name,
                            result_name: scoped.config.result_name,
                            result_sets: scoped.config.result_sets,
                            filters: scoped.config.filters,
                            facts: &scoped.config.facts,
                            search: &edition.root.search(),
                        },
                    )
                })
                div #scoped-search-results
                    .scoped-search-results
                    popover
                    role="dialog"
                    tabindex="-1"
                    aria-labelledby="scoped-search-results-label"
                    data-attr:aria-busy="$_busy ? 'true' : 'false'"
                    data-on:toggle="evt.newState === 'closed' && document.activeElement === document.body && document.getElementById('scoped-search-q').focus()"
                {
                    div class=(POPOVER_HEAD_CLASS) {
                        span #scoped-search-results-label class=(POPOVER_LABEL_CLASS) {
                            (scoped.config.label)
                        }
                        button
                            class=(POPOVER_CLOSE_CLASS)
                            type="button"
                            popovertarget="scoped-search-results"
                            popovertargetaction="hide"
                            aria-label="Close"
                        {
                            span aria-hidden="true" { "×" }
                        }
                    }
                    // Each answer replaces this placeholder's successor.
                    div.popover-results {}
                }
            }
        }
    }
}

/// A view's view-scoped search as configured: its label, and what its help
/// says about it and the project's search profile.
pub struct ScopedConfig<'a> {
    pub label: &'a str,
    /// What one of its results is (`search.scoped_result_name`).
    pub result_name: Option<&'a str>,
    /// The view lists configured result sets.
    pub result_sets: bool,
    /// It offers filters.
    pub filters: bool,
    pub facts: crate::presenter::search_service::HelpFacts<'a>,
}

/// The view-scoped search the header offers on a reading page: the view
/// it is scoped to, the view's name and its configuration.
struct ScopedSearch<'a> {
    view: &'a str,
    view_name: &'a str,
    config: ScopedConfig<'a>,
    /// The reading state of the page, sent with the search
    /// (`CarriedQuery::pairs`).
    carried: Vec<(std::borrow::Cow<'static, str>, String)>,
}

/// Project page: the project's views, each linking to its first chunk.
pub fn project_view_list(edition: &Edition<'_>, views: &[ListedView]) -> Markup {
    let root = edition.root;
    let page_body = html! {
        (edition_header(edition, Here::Elsewhere, PageHeading::InMain, None))
        main {
            article.content.views {
                h1 { (edition.title) }
                h2.views-heading { "Views" }
                ul.viewlist {
                    @for view in views {
                        li {
                            a.viewlink href=(root.chunk(&view.slug, 0)) { (view.label) }
                            @if let Some(fault) = &view.fault {
                                span.viewfault { (fault) }
                            }
                        }
                    }
                }
            }
        }
    };
    page_shell(edition.root, edition.theme, edition.title, page_body)
}

/// The project page from its landing TOC: each branch a heading over the
/// entries deeper than itself, each leaf and line an entry.
///
/// A link into a view the page would not list (`views`: published and
/// holding units) is left out, and a line left without a link with it;
/// a link to a view the project does not have shows its reason, so the
/// gap is visible.
pub fn landing_page(edition: &Edition<'_>, views: &[ListedView], toc: &[ResolvedEntry]) -> Markup {
    let listed = |link: &ResolvedLink| {
        matches!(link.unresolved, Some(Unresolved::NoView | Unresolved::NoSuchView))
            || views.iter().any(|v| link.view_name.as_deref() == Some(v.slug.as_str()))
    };
    let shown = |entry: &ResolvedEntry| match &entry.kind {
        ResolvedKind::Branch { .. } => false,
        ResolvedKind::Leaf(link) => listed(link),
        ResolvedKind::Line(_) => entry.links().any(&listed),
    };
    // Each entry's count of enclosing linked entries the page shows.
    let mut open: Vec<(i64, bool)> = Vec::new();
    let indents: Vec<usize> = toc
        .iter()
        .map(|entry| {
            open.retain(|&(depth, _)| depth < entry.depth);
            let indent = open.iter().filter(|&&(_, shown)| shown).count();
            if !matches!(entry.kind, ResolvedKind::Branch { .. }) {
                open.push((entry.depth, shown(entry)));
            }
            indent
        })
        .collect();
    let root = edition.root;
    let page_body = html! {
        (edition_header(edition, Here::Elsewhere, PageHeading::InMain, None))
        main {
            article.content.landing data-datei-part=(part_attr(&[Part::Menu])) {
                h1 { (edition.title) }
                @for (entry, indent) in toc.iter().zip(indents) {
                    @let indent = indent_style(indent);
                    @let kind = &entry.kind;
                    @match kind {
                        ResolvedKind::Branch { heading } => {
                            div .landing-heading
                                data-datei-part=(part_attr(&[Part::TocHeading]))
                                data-depth=(entry.depth)
                                style=[&indent]
                            { (heading) }
                        }
                        ResolvedKind::Leaf(link) => @if listed(link) {
                            div .landing-entry
                                data-datei-part=(part_attr(&[Part::TocLine]))
                                data-depth=(entry.depth)
                                style=[&indent]
                            { (toc_link(root, link, None, false, entry.depth)) }
                        }
                        ResolvedKind::Line(parts) => @if entry.links().any(&listed) {
                            div .landing-entry
                                data-datei-part=(part_attr(&[Part::TocLine]))
                                data-depth=(entry.depth)
                                style=[&indent]
                            {
                                @for part in parts {
                                    @match part {
                                        ResolvedPart::Text(text) => span.toc-text { (text) }
                                        ResolvedPart::Link(link) => @if listed(link) {
                                            (toc_link(root, link, None, false, entry.depth))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    page_shell(edition.root, edition.theme, edition.title, page_body)
}

/// The value of a `data-datei-part` attribute naming the parts `of`. The
/// parts are a contract with project themes (`chrome_contract::Part`):
/// moving a part to another element changes what a theme styles.
fn part_attr(of: &[Part]) -> String {
    of.iter().map(|p| p.name()).collect::<Vec<_>>().join(" ")
}

/// The inline style carrying a landing entry's indent, none at level 0.
fn indent_style(indent: usize) -> Option<String> {
    (indent > 0).then(|| format!("--toc-indent: {indent}"))
}

/// What a reading page shows of its finder: the finder, its notices, the
/// chips' outcome and the facts for the chip help.
pub struct FinderPanel<'a> {
    pub finder: &'a finder::Finder,
    pub notices: Vec<String>,
    pub chips: finder::ChipOutcome,
    pub help: Option<crate::presenter::search_service::HelpFacts<'a>>,
}

/// View reading page: one chunk of the edition, framed by chrome. The edition
/// content (`body_html`) is spliced verbatim and styled only by the edition's
/// own linked CSS + adopted fonts; the chrome (header, chunk nav) never
/// reaches it. A page opened from a search result (`back_to_results`)
/// carries the way back beside its chunk navigation.
/// A view with a view-scoped search (`scoped`) shows its form in the
/// edition header. A view with a finder (`finder`, with the texts of the
/// notices its request raised) shows it beside the text while its panel is
/// the one shown.
pub fn view_reading_page(
    edition: &Edition<'_>,
    view: &str,
    page: &ViewPage,
    finder: Option<FinderPanel<'_>>,
    scoped: Option<ScopedConfig<'_>>,
    back_to_results: Option<&str>,
) -> Markup {
    let root = edition.root;
    // `<head>` extras: the adopted-font links, and the image viewer's
    // script on a screen that shows a viewer. The per-view edition CSS is
    // imported into its layer by the shell (its 404-when-absent just leaves
    // the view unstyled).
    let statics = root.base().statics();
    let head_extra = html! {
        (render_font_head(&page.fonts, &statics))
        @if page.viewers.pane.is_some() || !page.viewers.modals.is_empty() {
            (shared_image_viewer::head_tag(&format!("{statics}/image-viewer")))
        }
    };
    let view_css = root.view_css(view);
    let label = page.labels.get(page.state.n).map(String::as_str).unwrap_or("");
    let labels = edition.labels;
    let nav = chunk_nav(root, view, page, labels);
    let heading = html! {
        (page.heading)
    };
    let heading = PageHeading::InHeader(heading);
    // The page-width marker is chrome's: the stylesheet reads it to set the
    // edition's measure, so the edition's own CSS never carries a width.
    let mut edition_attrs = vec![("class", Some("edition")), ("data-ignore", None)];
    if page.page_width == crate::ir::view_config::PageWidth::Page {
        edition_attrs.push(("data-page-width", Some("page")));
    }
    let scoped = scoped.map(|config| ScopedSearch {
        view,
        view_name: &page.heading,
        config,
        carried: page.state.carried.pairs(),
    });
    let header = edition_header(edition, Here::View(view), heading, scoped);
    let shown = page.panels.shown(page.state.carried.panel());
    let panel = html! {
        @match shown {
            Panel::Finder => {
                @if let Some(FinderPanel { finder, notices, chips, help }) = &finder {
                    ({
                        finder::finder_panel(
                            root,
                            view,
                            finder,
                            &page.state,
                            notices,
                            chips,
                            help.as_ref(),
                            labels,
                        )
                    })
                }
            }
            Panel::Toc => {
                @if let Some(name) = &page.toc_name {
                    @if let Some(table) = &page.panel_table {
                        ({
                            table_panel(
                                root,
                                view,
                                name,
                                table,
                                &page.state,
                                page.panel_filter.as_ref(),
                            )
                        })
                    } @else {
                        ({
                            toc_panel(
                                root,
                                view,
                                name,
                                &page.toc,
                                &page.state,
                                page.panel_filter.as_ref(),
                            )
                        })
                    }
                }
            }
            Panel::None => {}
        }
    };
    let drawer = panel_drawer(root, view, page, panel, labels);
    // `data-ignore`: the edition carries every TEI attribute as
    // `data-{attr}` (`@ref` is `data-ref`, `@style` is
    // `data-style`), which Datastar would read as its own.
    // The toggle states ride the wrapper as attributes the
    // edition's CSS selects on.
    let edition_body = with_toggle_state("div", &edition_attrs, PreEscaped(&page.body_html), &page.state.carried);
    let edition_body = reading_text(&UnitSteps::of(root, view, page), page, labels, edition_body);
    // With a pane, the text and the pane share a row beside the drawer,
    // which never wraps; without one the markup is the text's alone.
    let reading_body = match &page.viewers.pane {
        Some(pane) => html! {
            div.reading-body {
                (drawer)
                div.datei-reading-split { (edition_body) (image_viewers::image_pane(pane)) }
            }
        },
        None => html! {
            div.reading-body { (drawer) (edition_body) }
        },
    };
    let close = page.state.href(root, view, page.state.n, page.state.window_id.as_deref());
    let body = html! {
        (header)
        @if let Some(href) = back_to_results {
            div.landing-bar {
                a.back href=(href) { "← " (labels.back_to_results()) }
                (nav)
            }
        }
        main.reading {
            // The unit navigation stays in place while the body below
            // it scrolls. The unit's label is the page's `<title>` and
            // sits in the unit navigation.
            div.reading-top {
                @if back_to_results.is_none() { (nav) }
            }
            div.reading-scroll {
                // The panel sits beside the text, not above it: 930
                // entries in normal flow would push the edition off
                // the first screen.
                (reading_body)
            }
            // Outside the scroller, whose size containment would hold a
            // fixed overlay inside it.
            (image_viewers::image_modals(&page.viewers, &close))
        }
    };
    page_shell_with_head(root, edition.theme, label, Some(&view_css), head_extra, body)
}

/// The TOC panel beside the reading pane.
///
/// Chrome, not edition content — it renders here beside `chunk_nav`
/// rather than in `viewer`, which is the one shared IR→HTML surface.
///
/// A branch is a group holding every entry after it that is deeper than
/// itself; so is a linked entry with children, which keeps its own link
/// beside the group's toggle. A group's toggle is a link to this unit with
/// the group opened or closed (the state rides in the address), and only an
/// open group paints its entries. A group is open when the reader opened it
/// or it is on the path to the displayed unit, or links to it. A link that
/// resolves is a link; one that does not carries its reason and routes
/// nowhere.
///
/// A link into the view being read (`view`) carries the reader's carried
/// query in its href. Links into another view carry nothing.
///
/// With a fast filter (`filter`), its form opens the panel; with a term,
/// only the entries [`narrow_outline`] keeps are shown, matched by their
/// [`entry_label`], and a group holding a match is open.
fn toc_panel(
    root: &ProjectRoot,
    current_view: &str,
    name: &str,
    entries: &[ResolvedEntry],
    state: &ReadingState,
    filter: Option<&PanelFilter>,
) -> Markup {
    if entries.is_empty() {
        return html! {};
    }
    let (nav, matched) = toc_nav(root, current_view, entries, state, filter);
    panel_frame(root, current_view, name, state, filter, matched, nav)
}

/// The TOC panel's entries, as [`toc_panel`] shows them, and whether the
/// filter leaves one shown.
fn toc_nav(
    root: &ProjectRoot,
    current_view: &str,
    entries: &[ResolvedEntry],
    state: &ReadingState,
    filter: Option<&PanelFilter>,
) -> (Markup, bool) {
    let here = state.window_id.as_deref();
    let mut holds_current = vec![false; entries.len()];
    let narrowed = match filter.and_then(|f| f.filter.as_ref()) {
        Some(filter) => {
            let matches: Vec<bool> = entries.iter().map(|e| filter.keeps(&entry_label(&e.kind))).collect();
            narrow_outline(&outline_parents(entries.iter().map(|e| e.depth)), &matches)
        }
        None => vec![Narrowed::Shown; entries.len()],
    };
    let mut panel = TocPanel {
        root,
        current_view,
        here,
        entries,
        open: vec![false; entries.len()],
        shown: narrowed.iter().map(|n| n.shown()).collect(),
        carried_suffix: state.suffix(),
        state,
    };
    // Which groups hold the displayed unit: the one linking to it and
    // those enclosing it. A group encloses it when the unit appears
    // after it, before the next entry at the same or a shallower depth.
    if let Some(at) = entries.iter().position(|e| e.links().any(|l| panel.is_current(l))) {
        holds_current[at] = true;
        let mut depth = entries[at].depth;
        for i in (0..at).rev() {
            if entries[i].depth < depth {
                holds_current[i] = true;
                depth = entries[i].depth;
            }
        }
    }
    for (i, open) in panel.open.iter_mut().enumerate() {
        *open = narrowed[i].open(state.carried.groups(), &i.to_string(), holds_current[i]);
    }
    let matched = panel.shown.contains(&true);
    let nav = html! {
        nav.toc data-datei-part=(part_attr(&[Part::PanelToc])) { (panel.entries(0, entries.len())) }
    };
    (nav, matched)
}

/// The navigation panel's disclosure, named `name`, around its entries
/// (`entries`). With a fast filter, its form opens the panel and the
/// entries sit in the region its typing replaces ([`PANEL_FILTER_RESULTS`]),
/// after a notice when no entry matches (`matched` false).
fn panel_frame(
    root: &ProjectRoot,
    view: &str,
    name: &str,
    state: &ReadingState,
    filter: Option<&PanelFilter>,
    matched: bool,
    entries: Markup,
) -> Markup {
    html! {
        details.toc-panel {
            summary { (name) }
            @if let Some(filter) = filter {
                (panel_filter_form(root, view, state, filter))
                div #(PANEL_FILTER_RESULTS) { (filter_results(filter, matched, entries)) }
            } @else { (entries) }
        }
    }
}

/// What a navigation panel shows: a TOC's entries or a painted table.
pub enum PanelBody<'a> {
    Toc(&'a [ResolvedEntry]),
    Table(&'a PanelTable),
}

/// The content of the fast filter's region ([`PANEL_FILTER_RESULTS`]) for
/// the term `state` carries: the panel's entries narrowed as the page
/// narrows them, after the "no match" notice when none is left. The
/// fragment the filter's input requests as the reader types.
pub fn panel_filter_results(
    root: &ProjectRoot,
    view: &str,
    body: PanelBody<'_>,
    state: &ReadingState,
    filter: &PanelFilter,
) -> Markup {
    match body {
        PanelBody::Toc([]) => html! {},
        PanelBody::Toc(entries) => {
            let (nav, matched) = toc_nav(root, view, entries, state, Some(filter));
            filter_results(filter, matched, nav)
        }
        PanelBody::Table(table) => filter_results(filter, table.matched, table_entries(table, &state.carried)),
    }
}

/// `entries`, after the "no match" notice when a term leaves none
/// (`matched` false).
fn filter_results(filter: &PanelFilter, matched: bool, entries: Markup) -> Markup {
    html! {
        @if filter.filter.is_some() && !matched {
            p #(PANEL_FILTER_NOTICE).notice { "no match" }
        }
        (entries)
    }
}

/// The id of the fast filter's input, the focus of the page its Enter and
/// its clear link lead to.
const PANEL_FILTER_INPUT: &str = "toc-filter-q";
/// The id of the fast filter's "no match" notice.
const PANEL_FILTER_NOTICE: &str = "toc-filter-notice";
/// The id of the region holding the panel's entries under a fast filter,
/// which the filter's fragment replaces.
pub const PANEL_FILTER_RESULTS: &str = "toc-filter-results";
/// The path segment of the fast filter's fragment, after the view's.
pub const PANEL_FILTER_FRAGMENT: &str = "toc";

/// Sets the page's address to carry the typed term (`toc-q`), or none for
/// an empty input, so a reload or a copied address keeps it.
const PANEL_FILTER_ADDRESS: &str = "history.replaceState(history.state, '', \
     (u => (el.value ? u.searchParams.set('toc-q', el.value) : u.searchParams.delete('toc-q'), u))\
     (new URL(location.href)))";

/// The fast filter's clear button: empties the input, keeps
/// the focus in it and narrows the entries as typing does.
const PANEL_FILTER_CLEAR: &str = "(i => (i.value = '', i.focus(), \
     i.dispatchEvent(new Event('input'))))(document.getElementById('toc-filter-q'))";

/// The panel's fast filter: a GET form to this unit whose search input
/// sets the term (`toc-q`), keeping the reading state; Enter submits.
/// Typing requests the narrowed entries ([`panel_filter_results`]) for the
/// region holding them and sets the term in the page's address. One clear
/// button sits inside the input's end, shown while it holds text: a link to
/// this unit without the term, whose click empties the input instead. The
/// input is described by the "no match" notice while there is one.
fn panel_filter_form(root: &ProjectRoot, view: &str, state: &ReadingState, filter: &PanelFilter) -> Markup {
    let (action, position) = state.form_target(root, view);
    let inputs = state.hidden_inputs(position, Some(GROUP_FILTER_PARAM));
    let term = state.carried.groups().filter();
    let cleared = ReadingState { carried: state.carried.without_filter(), ..state.clone() };
    let clear = href_with(
        &cleared.href(root, view, state.n, state.window_id.as_deref()),
        PANEL_FILTER_INPUT,
    );
    let unit = match &state.window_id {
        Some(id) => format!("w={}", encode(id)),
        None => format!("n={}", state.n),
    };
    let narrow = shared_datastar::get(format!(
        "{}/{PANEL_FILTER_FRAGMENT}?{unit}{}{}&{GROUP_FILTER_PARAM}=",
        root.view(view),
        state.highlight.to_query_suffix(),
        cleared.suffix()
    ))
    .plus_js("encodeURIComponent(el.value)")
    .retry_never()
    .after(PANEL_FILTER_ADDRESS);
    html! {
        form.toc-filter method="get" action=(action) role="search" {
            div.toc-filter-field {
                input
                    #(PANEL_FILTER_INPUT)
                    type="search"
                    name=(GROUP_FILTER_PARAM)
                    value=(term)
                    aria-label=(filter.label)
                    placeholder=(filter.label)
                    autocomplete="off"
                    autofocus[state.focus.is(PANEL_FILTER_INPUT)]
                    aria-describedby=(PANEL_FILTER_NOTICE)
                    "data-on:input__debounce.200ms"=(narrow);
                a   .toc-filter-clear
                    href=(clear)
                    aria-label="Clear filter"
                    data-on:click__prevent=(PANEL_FILTER_CLEAR)
                { "\u{d7}" }
            }
            @for (key, value) in &inputs {
                input type="hidden" name=(key) value=(value);
            }
            input type="hidden" name=(FOCUS_PARAM) value=(PANEL_FILTER_INPUT);
        }
    }
}

/// What every entry of one [`toc_panel`] shares.
struct TocPanel<'a> {
    root: &'a ProjectRoot,
    current_view: &'a str,
    here: Option<&'a str>,
    entries: &'a [ResolvedEntry],
    /// Per entry: whether its group is open.
    open: Vec<bool>,
    /// Per entry: whether the panel's filter leaves it shown.
    shown: Vec<bool>,
    carried_suffix: String,
    state: &'a ReadingState,
}

/// The words a linked entry's toggle is named by: its label, or a line's
/// parts in order.
fn entry_label(kind: &ResolvedKind) -> String {
    match kind {
        ResolvedKind::Branch { heading } => heading.clone(),
        ResolvedKind::Leaf(link) => link.label.clone(),
        ResolvedKind::Line(parts) => parts
            .iter()
            .map(|part| match part {
                ResolvedPart::Text(text) => text.as_str(),
                ResolvedPart::Link(link) => link.label.as_str(),
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// The URL of a TOC link into `view`, with `carry` (opening with `&`)
/// after its own query.
pub fn toc_href(root: &ProjectRoot, view: &str, target: &LinkTarget, carry: Option<&str>) -> String {
    let base = root.view(view);
    let suffix = carry.unwrap_or("");
    match target {
        LinkTarget::View => format!("{base}{}", suffix.replacen('&', "?", 1)),
        LinkTarget::Window(window) => format!("{base}?w={}{suffix}", encode(window)),
        LinkTarget::Node(id) => format!("{base}?at={}{suffix}", encode(id)),
    }
}

/// One TOC link, or its label and reason when it does not resolve.
///
/// `carry` is the carried query of the view being read, given when the
/// link routes into it; it opens with `&`, so a link without a query of
/// its own turns the first into `?`. The slugs and ids are URL components
/// — a `@corresp` holding `&` or `#` would otherwise inject a second query
/// parameter or truncate the id at a fragment. Maud escapes the finished
/// URL for the attribute.
fn toc_link(root: &ProjectRoot, link: &ResolvedLink, carry: Option<&str>, current: bool, depth: i64) -> Markup {
    let (Some(view), None) = (&link.view_name, link.unresolved) else {
        // Unresolved: shown, not silently dropped, so a reader sees the
        // gap and an operator hears about it. The reason is a value from
        // resolution, never a sentence written here.
        return html! {
            span.toc-entry.toc-fault data-datei-part=(part_attr(&[Part::TocEntry])) data-depth=(depth) {
                (link.label)
                span.toc-faultreason { (link.unresolved.map(|r| r.as_str()).unwrap_or("")) }
            }
        };
    };
    let href = toc_href(root, view, &link.target, carry);
    html! {
        a   .toc-entry
            .toc-current[current]
            data-datei-part=(part_attr(&[Part::TocEntry]))
            data-depth=(depth)
            aria-current=[current.then_some("page")]
            href=(href)
        { (link.label) }
    }
}

/// The panel filled from one of the view's tables: a closed disclosure
/// above the text on a narrow screen, beside it on a wide one, like the
/// TOC panel. `table` is the painted table; with a fast filter, its form
/// opens the panel.
fn table_panel(
    root: &ProjectRoot,
    view: &str,
    name: &str,
    table: &PanelTable,
    state: &ReadingState,
    filter: Option<&PanelFilter>,
) -> Markup {
    panel_frame(
        root,
        view,
        name,
        state,
        filter,
        table.matched,
        table_entries(table, &state.carried),
    )
}

/// The painted table of a table panel. `data-ignore`: its cells carry every TEI attribute as
/// `data-{attr}`, which Datastar would read as its own.
fn table_entries(table: &PanelTable, carried: &CarriedQuery) -> Markup {
    with_toggle_state(
        "div",
        &[("class", Some("panel-table")), ("data-ignore", None)],
        PreEscaped(&table.html),
        carried,
    )
}

/// The panel as a drawer. While a panel is shown it is wrapped in
/// `.panel-drawer` with, when the view has two panels, a tab per panel (the
/// TOC first) and,
/// when the panel can be switched off, a handle on its right border that
/// links to the same page with `panel=none`. While collapsed, a narrow rail
/// holds the one link back. Every link carries the reading state.
fn panel_drawer(root: &ProjectRoot, view: &str, page: &ViewPage, panel: Markup, labels: &UiLabels) -> Markup {
    let shown = page.panels.shown(page.state.carried.panel());
    let finder = page.finder_label.as_deref();
    let toc = page.toc_name.as_deref().filter(|_| page.panels.toc);
    let href = |panel: Panel| page.state.panel_href(root, view, panel);
    let switchable = page.panels.switchable();
    match shown {
        Panel::None if switchable => {
            let back = page.panels.shown(None);
            html! {
                a   .panel-rail
                    href=(href(back))
                    title=(labels.open_panel())
                    aria-label=(labels.open_panel())
                { "\u{2630}" }
            }
        }
        Panel::None => html! {},
        _ => html! {
            div.panel-drawer.panel-drawer-finder[shown == Panel::Finder] {
                @if let (Some(finder), Some(toc)) = (finder, toc) {
                    @if page.panels.toc_switchable() {
                        nav.panel-tabs {
                            @for (tab, label) in [(Panel::Toc, toc), (Panel::Finder, finder)] {
                                a href=(href(tab)) aria-current=[(tab == shown).then_some("true")] {
                                    (label)
                                }
                            }
                        }
                    }
                }
                @if switchable {
                    a   .panel-handle
                        href=(href(Panel::None))
                        title=(labels.close_panel())
                        aria-label=(labels.close_panel())
                    {
                        svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" {
                            path
                                d="M10 3 5 8l5 5"
                                fill="none"
                                stroke="currentColor"
                                stroke-width="1.8"
                                stroke-linecap="round"
                                stroke-linejoin="round" {}
                        }
                    }
                }
                (panel)
            }
        },
    }
}

/// The id of the reading text, the focus of the page an arrow key leads to.
const READING_TEXT: &str = "datei-reading-text";

struct UnitSteps {
    prev: Option<String>,
    next: Option<String>,
}

impl UnitSteps {
    fn of(root: &ProjectRoot, view: &str, page: &ViewPage) -> Self {
        let shown = page.unit_nav == crate::ir::view_config::UnitNav::Shown;
        let n = page.state.n;
        let step = |to: usize, window_id: &Option<String>| page.state.href(root, view, to, window_id.as_deref());
        Self {
            prev: (shown && n > 0).then(|| step(n - 1, &page.prev_window_id)),
            next: (shown && n + 1 < page.labels.len()).then(|| step(n + 1, &page.next_window_id)),
        }
    }
}

/// An element of its own: Datastar reads no attribute of the edition's `data-ignore` element.
fn reading_text(steps: &UnitSteps, page: &ViewPage, labels: &UiLabels, edition_body: Markup) -> Markup {
    let turn = |url: &Option<String>| url.as_ref().map(|url| PageTurn::Navigate(href_with(url, READING_TEXT)));
    let keys = page_keys(turn(&steps.prev), turn(&steps.next)).map(PageKeys::only_when_focused);
    let name = match page.labels.get(page.state.n).map(String::as_str) {
        None | Some("") => labels.edition_text().to_string(),
        Some(unit) => format!("{}: {unit}", labels.edition_text()),
    };
    html! {
        section
            #(READING_TEXT)
            .reading-text
            aria-label=(name)
            tabindex=[keys.is_some().then_some("0")]
            autofocus[keys.is_some() && page.state.focus.is(READING_TEXT)]
            data-on:keydown=[keys]
        { (edition_body) }
    }
}

/// Chunk navigation (chrome), in four groups: what the reader shows or
/// hides (the slots' show/hide form), the units
/// (prev/next links around the unit's label or the unit filter), the
/// reader's choices (the column control and the toggles), and the buttons
/// that open a popover slot. A single-unit view shows just its label; a
/// view whose `view.unit_nav` is hidden leaves the units' group empty.
/// Every step link stays in the view, so each carries the reading state.
fn chunk_nav(root: &ProjectRoot, view: &str, page: &ViewPage, labels: &UiLabels) -> Markup {
    let state = &page.state;
    let n = state.n;
    let total = page.labels.len();
    let label = page.labels.get(n).map(String::as_str).unwrap_or("");
    let steps = UnitSteps::of(root, view, page);
    // The show/hide forms for this unit, addressed by window id where the
    // view pages windows and by position otherwise.
    let (toggles_action, toggles_position) = state.form_target(root, view);
    let carried = &state.carried;
    let shows_slots = carried.hideable_slots().iter().any(|slot| !carried.is_popover_slot(&slot.name));
    html! {
        nav.chunknav {
            div.nav-show {
                @if shows_slots {
                    ({
                        slot_toggles_form(
                            &toggles_action,
                            &state.hidden_inputs(toggles_position, Some("hide-slot")),
                            carried,
                        )
                    })
                }
            }
            div.nav-units {
                @if page.unit_nav == crate::ir::view_config::UnitNav::Shown {
                    @if total > 1 {
                        @if let Some(prev) = &steps.prev {
                            a   .navlink
                                href=(prev)
                                title=(labels.previous_unit())
                                aria-keyshortcuts="ArrowLeft"
                                aria-label=(labels.previous_unit())
                            { "←" }
                        } @else {
                            span.navlink.disabled aria-hidden="true" { "←" }
                        }
                        @let unit_select = &page.unit_select_label;
                        @match unit_select {
                            Some(select_label) => (unit_filter(root, view, page, select_label))
                            None => span.navpos { (label) }
                        }
                        @if let Some(next) = &steps.next {
                            a   .navlink
                                href=(next)
                                title=(labels.next_unit())
                                aria-keyshortcuts="ArrowRight"
                                aria-label=(labels.next_unit())
                            { "→" }
                        } @else {
                            span.navlink.disabled aria-hidden="true" { "→" }
                        }
                    } @else {
                        span.navpos { (label) }
                    }
                }
            }
            div.nav-choices {
                @if let Some(control) = &page.column_control { (control) }
                @if let Some(controls) = &page.toggle_controls { (controls) }
            }
            div.nav-info {
                (popover_buttons(carried))
                (image_viewers::viewer_controls(root, view, state, &page.viewers))
            }
        }
    }
}

/// The unit filter: a GET form to the view whose text input names a unit
/// by its distinct label ([`distinct_labels`]). It shows the current unit's
/// label until the reader types, is labelled by `label` for assistive
/// technology, and keeps the reading state. It also carries the current
/// position as `n`, which `unit` beats: a label the view does not have, or
/// none, stays on the current unit. Focusing or typing in the input
/// requests the list of units containing the text, which fills the list
/// under it ([`unit_list`]); Enter submits the typed label.
fn unit_filter(root: &ProjectRoot, view: &str, page: &ViewPage, label: &str) -> Markup {
    let action = root.view(view);
    let inputs = page.state.hidden_inputs(vec![("n", page.state.n.to_string())], None);
    let labels = distinct_labels(&page.labels);
    let current = labels.get(page.state.n).map(String::as_str).unwrap_or("");
    let units = shared_datastar::get(format!(
        "{}/units?n={}{}{}&q=",
        action,
        page.state.n,
        page.state.highlight.to_query_suffix(),
        page.state.suffix()
    ))
    .plus_js("encodeURIComponent(el.value)")
    .retry_never();
    html! {
        form.unit-select method="get" action=(action) {
            // The ids are prefixed: the edition body carries the source's
            // `xml:id`s.
            label.sr-only for="unit-select-q" { (label) }
            input
                #unit-select-q
                type="text"
                name=(UNIT_PARAM)
                placeholder=(current)
                autocomplete="off"
                data-on:focus=(units)
                "data-on:input__debounce.150ms"=(units);
            div #(unit_list::LIST_ID).unit-select-list {}
            @for (key, value) in &inputs {
                input type="hidden" name=(key) value=(value);
            }
        }
    }
}

/// `labels` made distinct in order: the second and later uses of a label
/// carry their count, ` (2)`, ` (3)`, so each names one unit.
pub fn distinct_labels(labels: &[String]) -> Vec<String> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    labels
        .iter()
        .map(|label| {
            let count = seen.entry(label.as_str()).or_default();
            *count += 1;
            if *count == 1 {
                label.clone()
            } else {
                format!("{label} ({count})")
            }
        })
        .collect()
}

/// The scoped-search form's `data-on:submit`: for a non-blank `q`, shows the popover and submits
/// the form's fields to `url`; a blank `q` does nothing.
fn scoped_submit(url: &str) -> shared_datastar::Get {
    shared_datastar::get(url)
        .form()
        .retry_never()
        .when("el.elements.q.value.trim()")
        .after("document.getElementById('scoped-search-results').togglePopover(true)")
}

/// The cascade layers, lowest first: the chrome's defaults for the edition's
/// content, the edition's view CSS, the chrome stylesheet, a project's
/// theme. A rule in a later layer wins over one in an earlier layer whatever
/// their specificity, so the edition's CSS overrides the content defaults,
/// the chrome holds against the edition's CSS and a theme against the
/// chrome. `datei-server`'s `serve/chrome.css` writes the two chrome layers' names itself;
/// its stylesheet tests hold them to these.
pub const LAYERS: [&str; 4] = [CONTENT_LAYER, EDITION_LAYER, CHROME_LAYER, PROJECT_LAYER];
pub const CONTENT_LAYER: &str = "datei-content";
pub const EDITION_LAYER: &str = "datei-edition";
pub const CHROME_LAYER: &str = "datei-chrome";
pub const PROJECT_LAYER: &str = "project";

impl TocPanel<'_> {
    /// Whether `link` routes to the displayed unit: a window of this
    /// view, the one on screen; or this view itself, when it shows no
    /// window.
    fn is_current(&self, link: &ResolvedLink) -> bool {
        link.is_link()
            && link.view_name.as_deref() == Some(self.current_view)
            && match &link.target {
                LinkTarget::Window(window) => self.here == Some(window.as_str()),
                LinkTarget::View => self.here.is_none(),
                LinkTarget::Node(_) => false,
            }
    }

    fn link(&self, link: &ResolvedLink, depth: i64) -> Markup {
        let into_this_view = link.view_name.as_deref() == Some(self.current_view);
        let carry = into_this_view.then_some(self.carried_suffix.as_str());
        toc_link(self.root, link, carry, self.is_current(link), depth)
    }

    /// The entries `from..to`, each branch or linked entry holding the run
    /// after it that is deeper than itself.
    fn entries(&self, from: usize, to: usize) -> Markup {
        let mut items = Vec::new();
        let mut i = from;
        while i < to {
            let entry = &self.entries[i];
            let end = (i + 1..to).find(|&k| self.entries[k].depth <= entry.depth).unwrap_or(to);
            // A hidden entry's own entries are hidden with it.
            if !self.shown[i] {
                i = end;
                continue;
            }
            let own = match &entry.kind {
                ResolvedKind::Branch { heading } => html! {
                    (heading)
                },
                ResolvedKind::Leaf(link) => self.link(link, entry.depth),
                ResolvedKind::Line(parts) => self.line(parts, entry.depth),
            };
            let is_branch = matches!(entry.kind, ResolvedKind::Branch { .. });
            if is_branch || end > i + 1 {
                let open = self.open[i];
                // A group's key is its entry's index in the TOC, the same
                // on every unit.
                let href = format!(
                    "{}#toc-g{i}",
                    self.state.group_href(self.root, self.current_view, &i.to_string(), !open)
                );
                let expanded = if open { "true" } else { "false" };
                let group = html! {
                    div .toc-group
                        data-datei-part=(part_attr(&[Part::TocGroup]))
                        data-depth=(entry.depth)
                        id=(format!("toc-g{i}"))
                    {
                        div.toc-summary {
                            @if let ResolvedKind::Branch { heading } = &entry.kind {
                                a   .toc-toggle
                                    data-datei-part=(part_attr(&[Part::TocToggle, Part::TocHeading]))
                                    data-depth=(entry.depth)
                                    href=(href)
                                    aria-expanded=(expanded)
                                { (heading) }
                            } @else {
                                a   .toc-toggle
                                    data-datei-part=(part_attr(&[Part::TocToggle]))
                                    href=(href)
                                    aria-expanded=(expanded)
                                    aria-label=(format!("Entries of {}", entry_label(&entry.kind))) {}
                                (own)
                            }
                        }
                        @if open {
                            @let children: &[Part] = if entry.grid {
                                &[Part::TocChildren, Part::TocGrid]
                            } else {
                                &[Part::TocChildren]
                            };
                            div .toc-children
                                .toc-grid[entry.grid]
                                data-datei-part=(part_attr(children))
                            { (self.entries(i + 1, end)) }
                        }
                    }
                };
                items.push(group);
            } else {
                items.push(own);
            }
            i = end;
        }
        html! {
            @for item in items { (item) }
        }
    }

    fn line(&self, parts: &[ResolvedPart], depth: i64) -> Markup {
        html! {
            div.toc-line data-datei-part=(part_attr(&[Part::TocLine])) data-depth=(depth) {
                @for part in parts {
                    @match part {
                        ResolvedPart::Text(text) => span.toc-text { (text) }
                        ResolvedPart::Link(link) => (self.link(link, depth))
                    }
                }
            }
        }
    }
}

/// The query parameter a unit filter submits: a unit's distinct label.
pub const UNIT_PARAM: &str = "unit";

#[cfg(test)]
mod scoped_search_help_tests {
    use super::*;

    #[test]
    fn the_scoped_form_has_a_help_button_naming_its_popover() {
        let root = ProjectRoot::new(&Base::default(), "bibles");
        let edition = Edition {
            root: &root,
            title: "Bibles",
            links: Vec::new(),
            theme: None,
            labels: &UiLabels::DEFAULT,
        };
        let heading = html! {
            "Genesis"
        };
        let html = edition_header(
            &edition,
            Here::Elsewhere,
            PageHeading::InHeader(heading),
            Some(ScopedSearch {
                view: "bible",
                view_name: "Genesis",
                config: ScopedConfig {
                    label: "Search the Bible",
                    result_name: Some("a chapter"),
                    result_sets: false,
                    filters: false,
                    facts: crate::presenter::search_service::HelpFacts {
                        substitutions: vec![("th", "t")],
                        escapable: Vec::new(),
                        notes: crate::presenter::search_service::NotesIndexed::None,
                    },
                },
                carried: Vec::new(),
            }),
        )
        .into_string();
        assert!(html.contains(
            r#"<button class="scoped-search-help" type="button" popovertarget="scoped-search-help" aria-label="Search help">?</button>"#
        ));
        let popover = html.split(r#"<div id="scoped-search-help""#).nth(1).expect("the help popover");
        assert!(popover.contains("Search this view"));
        assert!(popover.contains("<p class=\"intro\">Searches only within <strong>‘Genesis’</strong>."));
        assert!(popover.contains("<li>th → t</li>"));
        assert!(popover.contains("In this view, one result is <strong>a chapter</strong>."));
        assert!(popover.contains("at least 2 before the *"));
        assert!(popover.contains("at least 3 between the two *"));
        assert!(popover.contains("<h2>Writing a search</h2>"));
        assert!(popover.contains("<h2>Normalization</h2>"));
        assert!(popover.contains("<h2>Not searchable</h2>"));
        assert!(popover.contains("Upper and lower case count as the same."));
        assert!(popover.contains("<h2>Limits</h2>"));
        assert!(popover.contains(r#"<a href="/bibles/search">"#));
    }

    #[test]
    fn the_scoped_form_searches_normalized_without_typo_tolerance() {
        let root = ProjectRoot::new(&Base::default(), "bibles");
        let edition = Edition {
            root: &root,
            title: "Bibles",
            links: Vec::new(),
            theme: None,
            labels: &UiLabels::DEFAULT,
        };
        let heading = html! {
            "Genesis"
        };
        let html = edition_header(
            &edition,
            Here::Elsewhere,
            PageHeading::InHeader(heading),
            Some(ScopedSearch {
                view: "bible",
                view_name: "Genesis",
                config: ScopedConfig {
                    label: "Search the Bible",
                    result_name: None,
                    result_sets: false,
                    filters: false,
                    facts: crate::presenter::search_service::HelpFacts {
                        substitutions: Vec::new(),
                        escapable: Vec::new(),
                        notes: crate::presenter::search_service::NotesIndexed::None,
                    },
                },
                carried: Vec::new(),
            }),
        )
        .into_string();
        assert!(html.contains(r#"<input type="hidden" name="form" value="norm">"#));
    }
}

#[cfg(test)]
mod panel_filter_tests {
    use super::*;

    #[test]
    fn the_filter_scripts_name_the_term_parameter_and_the_input() {
        assert!(PANEL_FILTER_ADDRESS.contains(&format!("'{GROUP_FILTER_PARAM}'")));
        assert!(PANEL_FILTER_CLEAR.contains(&format!("getElementById('{PANEL_FILTER_INPUT}')")));
    }
}
