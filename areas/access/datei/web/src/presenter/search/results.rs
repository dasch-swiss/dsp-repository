//! The results of a search page: its views, listings, groups and entries,
//! or the entries of one listing or group shown on their own.

use maud::{html, Markup};

use super::thousands;
use crate::ir::search_query::{Mark, Snippet, GROUPS_PER_PAGE};
use crate::ir::ui_labels::{fill, UiLabels};
use crate::presenter::search_page::{
    ContentModel, EntriesModel, EntriesPage, EntryModel, GroupModel, GroupsModel, ListingModel, PageLinks, ViewModel,
};
use crate::viewer::focus::{href_with, Focus};

/// The results of `views`: the entries shown on their own when the page
/// shows a listing's or a group's, else every view.
pub fn results(views: &[ViewModel], labels: &UiLabels) -> Markup {
    if let Some(own) = shown_on_its_own(views) {
        return on_its_own(&own, labels);
    }
    html! {
        div.result-views {
            @for view in views {
                details.view open {
                    summary {
                        h2 { (view.label) }
                        @if let (Some(total), [listing]) = (view.entries_total, view.listings.as_slice()) {
                            span.count { (count(total, listing.at_least)) }
                        }
                    }
                    div.view-body {
                        @for listing in &view.listings {
                            (listing_section(listing, view.listings.len() > 1, labels))
                        }
                    }
                }
            }
        }
    }
}

/// One listing; headed by its name and count when its view has several.
fn listing_section(listing: &ListingModel, headed: bool, labels: &UiLabels) -> Markup {
    html! {
        section.listing {
            @if headed {
                h3 {
                    (listing.name)
                    span.count { (count(listing.entries_total, listing.at_least)) }
                }
            }
            @let content = &listing.content;
            @match content {
                ContentModel::Entries(entries) => {
                    (entries_list(entries, listing.at_least, &listing.name))
                }
                ContentModel::Groups(groups) => (groups_section(listing, groups, labels))
            }
        }
    }
}

/// A page of groups: the way back when the listing is shown on its own,
/// then the paging above them when it has more than one.
fn groups_section(listing: &ListingModel, groups: &GroupsModel, labels: &UiLabels) -> Markup {
    html! {
        @if let Some(href) = &groups.overview_href {
            a.back href=(href) { "← All results" }
        }
        @if let Some(page) = &groups.page { (resolved_notice(page)) }
        @if let Some(page) = groups.page.as_ref().filter(|p| p.count > 1) {
            @let first = (page.number - 1) * GROUPS_PER_PAGE + 1;
            @let last = (page.number * GROUPS_PER_PAGE).min(groups.total);
            ({
                paging(
                    page,
                    &listing.name,
                    &format!(
                        "Groups {}–{} of {}",
                        thousands(first),
                        thousands(last),
                        thousands(groups.total),
                    ),
                    labels,
                )
            })
        }
        @for group in &groups.items {
            details.group open {
                summary {
                    h3 { (group_label(group)) }
                    span.count { (count(group.entries.total, listing.at_least)) }
                }
                div.group-body {
                    ({
                        entries_list(
                            &group.entries,
                            listing.at_least,
                            &format!("{}, {}", listing.name, group_label(group)),
                        )
                    })
                }
            }
        }
    }
}

/// A group's heading: its value's label; "Other" for the entries in no
/// value.
fn group_label(group: &GroupModel) -> &str {
    group.value.as_ref().map_or("Other", |v| v.label.as_str())
}

/// The first entries of a listing or group, and "Show all" when it has
/// more; `context` names it for the link's accessible name.
fn entries_list(entries: &EntriesModel, at_least: bool, context: &str) -> Markup {
    html! {
        (entry_items(&entries.items))
        @if let Some(href) = &entries.show_all_href {
            @let total = count(entries.total, at_least);
            a.show-all href=(href) aria-label=(format!("Show all {total} entries in {context}")) {
                "Show all "
                (total)
            }
        }
    }
}

/// Entries as a list, the first "Other passages" entry under that
/// subheading.
fn entry_items(items: &[EntryModel]) -> Markup {
    html! {
        ul.entries {
            @for (i, entry) in items.iter().enumerate() {
                li {
                    @if entry.other_passage && !(i > 0 && items[i - 1].other_passage) {
                        div.other-passages { "Other passages" }
                    }
                    (entry_markup(entry))
                }
            }
        }
    }
}

/// One entry: the whole of it one link, or a plain block when it is on no
/// reading page.
fn entry_markup(entry: &EntryModel) -> Markup {
    let inner = html! {
        span.entry-head {
            @if let Some(label) = &entry.label {
                span.entry-label { (label) }
            }
            @let link_and_unit = (&entry.link, &entry.unit_label);
            @match link_and_unit {
                (Some(_), Some(unit)) => span.entry-unit { (unit) }
                (Some(_), None) => {}
                (None, _) => span.entry-unit { "Not on any reading page" }
            }
        }
        (snippet_markup(entry))
    };
    match &entry.link {
        Some(href) => html! {
            a.entry href=(href) { (inner) }
        },
        None => html! {
            div.entry { (inner) }
        },
    }
}

/// The entry's snippet, its hits marked, then its chips: "approximate" when
/// a mark is, and one per reading.
fn snippet_markup(entry: &EntryModel) -> Markup {
    let Some(snippet) = &entry.snippet else {
        return html! {};
    };
    let approximate = snippet.marks.iter().any(|m| m.approximate);
    html! {
        span.snippet {
            span.snippet-text lang=[snippet.lang.as_deref()] dir="auto" {
                @for (text, mark) in snippet_parts(snippet) {
                    @match mark {
                        None => (text)
                        Some(m) if m.approximate => mark.approx { (text) }
                        Some(_) => mark { (text) }
                    }
                }
            }
            @if approximate {
                span.chip { "approximate" }
            }
            @for reading in &entry.readings {
                span.chip { (reading) }
            }
        }
    }
}

/// The snippet's text cut at its marks, each part with its mark. The
/// marks are ascending, disjoint ranges of Unicode scalar values within the
/// text, one per token (see [`Snippet::marks`]).
fn snippet_parts(snippet: &Snippet) -> Vec<(String, Option<&Mark>)> {
    let chars: Vec<char> = snippet.text.chars().collect();
    let slice = |from: usize, to: usize| chars[from..to].iter().collect::<String>();
    let mut parts = Vec::new();
    let mut at = 0;
    for mark in &snippet.marks {
        if mark.start > at {
            parts.push((slice(at, mark.start), None));
        }
        parts.push((slice(mark.start, mark.end), Some(mark)));
        at = mark.end;
    }
    if at < chars.len() {
        parts.push((slice(at, chars.len()), None));
    }
    parts
}

/// A listing's or a group's entries shown on their own, with the paging.
struct OnItsOwn<'a> {
    view: &'a str,
    title: String,
    at_least: bool,
    entries: &'a EntriesModel,
    page: &'a EntriesPage,
}

/// The entries the page shows on their own, if it does.
fn shown_on_its_own(views: &[ViewModel]) -> Option<OnItsOwn<'_>> {
    views.iter().find_map(|view| {
        view.listings.iter().find_map(|listing| {
            let (title, entries) = match &listing.content {
                ContentModel::Entries(entries) => (listing.name.clone(), entries),
                ContentModel::Groups(groups) => {
                    let group = groups.items.iter().find(|g| g.entries.page.is_some())?;
                    (format!("{} · {}", listing.name, group_label(group)), &group.entries)
                }
            };
            Some(OnItsOwn {
                view: &view.label,
                title,
                at_least: listing.at_least,
                page: entries.page.as_ref()?,
                entries,
            })
        })
    })
}

fn on_its_own(own: &OnItsOwn<'_>, labels: &UiLabels) -> Markup {
    let total = own.entries.total;
    let noun = if total == 1 && !own.at_least {
        "entry"
    } else {
        "entries"
    };
    html! {
        section.on-its-own {
            a.back href=(own.page.overview_href) { "← All results" }
            div.on-its-own-head {
                span.kicker { (own.view) }
                div.title-row {
                    h2 { (own.title) }
                    span.count { (count(total, own.at_least)) " " (noun) }
                }
            }
            (resolved_notice(&own.page.links))
            ({
                paging(
                    &own.page.links,
                    &own.title,
                    &page_of(&own.page.links, labels),
                    labels,
                )
            })
            (entry_items(&own.entries.items))
        }
    }
}

/// The notice of a page asked for past the last.
pub fn resolved_notice(page: &PageLinks) -> Markup {
    html! {
        @if let Some(asked) = page.resolved_from {
            p.notice { "Page " (asked) " does not exist; showing page " (page.number) "." }
        }
    }
}

/// "Page 1 of 3": the place of `page` among its pages.
pub fn page_of(page: &PageLinks, labels: &UiLabels) -> String {
    fill(
        labels.page_of(),
        &[("number", &page.number.to_string()), ("count", &page.count.to_string())],
    )
}

/// The previous and next links around `position`, the page's place among
/// the pages of `title`.
pub fn paging(page: &PageLinks, title: &str, position: &str, labels: &UiLabels) -> Markup {
    paging_at(page, title, position, None, labels)
}

/// [`paging`] inside a region the reader can collapse. With a `place`, the
/// links have the ids `{prefix}prev` and `{prefix}next`, each names as the
/// focus of the page it leads to the same link there, or the other one when
/// that page has no such link (the first has no "Previous", the last no
/// "Next"), and the one the request names is autofocused, so the region that
/// holds it stays open on that page.
pub fn paging_at(
    page: &PageLinks,
    title: &str,
    position: &str,
    place: Option<(&str, &Focus)>,
    labels: &UiLabels,
) -> Markup {
    let named = |template: &str| fill(template, &[("title", title)]);
    let link = |href: &str, side: &str| -> (String, Option<String>, bool) {
        match place {
            Some((prefix, focus)) => {
                let id = format!("{prefix}{side}");
                let lands = match side {
                    "prev" if page.number == 2 => "next",
                    "next" if page.number + 1 == page.count => "prev",
                    side => side,
                };
                (href_with(href, &format!("{prefix}{lands}")), Some(id.clone()), focus.is(&id))
            }
            None => (href.to_string(), None, false),
        }
    };
    html! {
        nav.paging aria-label=(named(labels.pages_of())) {
            @if let Some(href) = &page.prev_href {
                @let (href, id, autofocus) = link(href, "prev");
                a   id=[id]
                    href=(href)
                    autofocus[autofocus]
                    aria-label=(named(labels.previous_page()))
                    title=(named(labels.previous_page()))
                { "←" }
            }
            span aria-current="page" { (position) }
            @if let Some(href) = &page.next_href {
                @let (href, id, autofocus) = link(href, "next");
                a   id=[id]
                    href=(href)
                    autofocus[autofocus]
                    aria-label=(named(labels.next_page()))
                    title=(named(labels.next_page()))
                { "→" }
            }
        }
    }
}

/// A number of entries; "at least" when a term cap dropped terms.
fn count(n: usize, at_least: bool) -> String {
    if at_least {
        format!("at least {}", thousands(n))
    } else {
        thousands(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(text: &str, marks: &[(usize, usize, bool)]) -> Snippet {
        Snippet {
            text: text.into(),
            marks: marks
                .iter()
                .map(|&(start, end, approximate)| Mark { start, end, approximate })
                .collect(),
            lang: None,
        }
    }

    #[test]
    fn a_snippet_is_cut_at_its_marks_by_characters() {
        let s = snippet("ſu ojo … ὀφθαλμός", &[(3, 6, false), (9, 17, true)]);
        let parts = snippet_parts(&s);
        let parts: Vec<(&str, Option<bool>)> = parts
            .iter()
            .map(|(text, mark)| (text.as_str(), mark.map(|m| m.approximate)))
            .collect();
        assert_eq!(
            parts,
            [
                ("ſu ", None),
                ("ojo", Some(false)),
                (" … ", None),
                ("ὀφθαλμός", Some(true)),
            ]
        );
    }

    fn entry(label: Option<&str>, link: Option<&str>) -> EntryModel {
        EntryModel {
            label: label.map(String::from),
            other_passage: false,
            link: link.map(String::from),
            unit_label: None,
            readings: vec!["wit-a".into()],
            snippet: Some(snippet("ojo", &[(0, 3, false)])),
        }
    }

    #[test]
    fn an_entry_on_no_reading_page_is_no_link() {
        let html = entry_markup(&entry(Some("GEN 1"), None)).into_string();
        assert!(html.starts_with(
            r#"<div class="entry"><span class="entry-head"><span class="entry-label">GEN 1</span><span class="entry-unit">Not on any reading page</span></span>"#
        ));
        let html = entry_markup(&entry(None, None)).into_string();
        assert!(html.starts_with(
            r#"<div class="entry"><span class="entry-head"><span class="entry-unit">Not on any reading page</span></span>"#
        ));
    }

    #[test]
    fn an_entry_shows_its_readings_after_its_snippet() {
        let html = entry_markup(&entry(Some("GEN 1"), Some("/x"))).into_string();
        assert!(html.contains(
            r#"<span class="snippet-text" dir="auto"><mark>ojo</mark></span><span class="chip">wit-a</span>"#
        ));
    }
}
