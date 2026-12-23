//! The History page, `GET /vre-bridge/history`, and the bridge's history as its pages show it:
//! one phrase per event, the same on the status page's recent entries and on the History page.

use maud::{html, Markup};
use mosaic_tiles::button::{button, ButtonSize, ButtonType, ButtonVariant};
use mosaic_tiles::link::link;
use mosaic_tiles::select::select;
use mosaic_tiles::table::{table, table_cell, table_head_cell};

use crate::overrides::{banner, Drift};
use crate::{render, Frame, H1, HISTORY_HREF, MUTED};

/// One page of entries and what the filter offers.
#[derive(Debug, Clone, Copy)]
pub struct Listing<'a> {
    /// The filter's choices besides "All projects", sorted.
    pub projects: &'a [String],
    /// Newest first.
    pub entries: &'a [Entry<'a>],
    /// The next page's URL, when older entries exist.
    pub older: Option<&'a str>,
}

/// The History page, of `project` alone when given: titled "History" or "History: 0803"; the
/// drift banner under its heading when the effective allowlist differs from the environment's.
#[must_use]
pub fn page(
    frame: &Frame<'_>,
    project: Option<&str>,
    listing: Result<Listing<'_>, NoHistory>,
    drift: Option<Drift<'_>>,
) -> Markup {
    let title = match project {
        Some(project) => format!("History: {project}"),
        None => "History".to_owned(),
    };
    let content = match listing {
        Ok(listing) => listed(&title, project, listing, drift),
        Err(why) => {
            let line = no_history_line(why);
            html! {
                div class="flex flex-col gap-4 py-12" {
                    h1 class=(H1) { (title) }
                    @if let Some(drift) = drift { (banner(drift)) }
                    (line)
                }
            }
        }
    };
    render(frame, &title, frame.nav(), content)
}

fn listed(title: &str, project: Option<&str>, listing: Listing<'_>, drift: Option<Drift<'_>>) -> Markup {
    let filter = filter_form(project, listing.projects);
    let table = entries_table(title, listing.entries);
    html! {
        div class="flex flex-col gap-8 py-12" {
            div class="flex flex-wrap items-center justify-between gap-4" {
                h1 class=(H1) { (title) }
                (filter)
            }
            @if let Some(drift) = drift { (banner(drift)) }
            (table)
            @if let Some(older) = listing.older {
                nav class="flex justify-end" aria-label="History pages" {
                    (link("Older entries", older))
                }
            }
        }
    }
}

/// "All projects" and each of `projects`, `project` selected; sent by `GET`.
fn filter_form(project: Option<&str>, projects: &[String]) -> Markup {
    let choices = select("project", "Project")
        .label_hidden()
        .placeholder("All projects")
        .options(projects.iter().map(|p| (p.as_str(), p.as_str())))
        .selected(project.unwrap_or_default());
    let submit = button("Filter")
        .variant(ButtonVariant::Secondary)
        .size(ButtonSize::Compact)
        .button_type(ButtonType::Submit);
    html! {
        form class="flex items-center gap-2" method="get" action=(HISTORY_HREF) { (choices) (submit) }
    }
}

/// Why a page shows no entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoHistory {
    /// The history file could not be opened or read.
    Unavailable,
    /// `EDITOR_DB_DIR` is unset.
    NotKept,
}

/// One event as a row: when, which project, what happened and by whom.
#[derive(Debug, Clone, Copy)]
pub struct Entry<'a> {
    /// `2026-12-15 09:58`, in UTC.
    pub when: &'a str,
    /// `2026-12-15T09:58:00Z`, for `<time datetime>`.
    pub datetime: &'a str,
    pub project: Option<&'a str>,
    pub what: What<'a>,
    pub by: By<'a>,
}

/// What happened. A reason is the outcome line's word (`unreachable`, `public-guard`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What<'a> {
    Refreshed,
    Unchanged,
    Empty,
    RefreshFailed(Option<&'a str>),
    RefreshRefused(Option<&'a str>),
    /// A refresh a member started, not ended yet.
    RefreshRunning,
    /// `restart` when the process ended before the refresh did.
    RefreshInterrupted {
        restart: bool,
    },
    /// A member's refresh that was refused before it began (`lock_held`, `not_allowlisted`,
    /// `no_space`).
    RefreshNotStarted(Option<&'a str>),
    /// The project left the allowlist and its data was taken offline.
    Withdrawn,
    RemovalFailed(Option<&'a str>),
    NightlyRun {
        minutes: u64,
    },
    NightlyRunRunning,
    NightlyRunInterrupted {
        restart: bool,
    },
    Override(Change<'a>),
}

/// An override's change to the allowlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change<'a> {
    Added {
        server: &'a str,
    },
    Removed,
    Moved {
        from: &'a str,
        to: &'a str,
    },
    /// A change this build cannot read.
    Unknown,
}

/// Who started it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By<'a> {
    /// A member, by display name.
    Member(&'a str),
    /// An account id the directory no longer knows.
    RemovedAccount,
    /// The directory could not be asked.
    NameUnavailable,
    NightlyRun,
    BridgeStart,
    Operator,
    /// The row names no one.
    Nobody,
}

/// A reason word as text: `public-guard` reads "public guard".
pub(crate) fn reason_words(reason: &str) -> String {
    match reason {
        "no-space" | "no_space" => "not enough free space".to_owned(),
        _ => reason.replace(['-', '_'], " "),
    }
}

fn with_reason(what: &str, reason: Option<&str>) -> String {
    match reason {
        Some(reason) => format!("{what}: {}", reason_words(reason)),
        None => what.to_owned(),
    }
}

impl What<'_> {
    /// The row's text: "Refreshed", "Refresh failed: unreachable", "Nightly run, 9 min".
    #[must_use]
    pub fn phrase(self) -> String {
        let interrupted = |what: &str, restart: bool| {
            if restart {
                format!("{what} interrupted by a restart")
            } else {
                format!("{what} interrupted")
            }
        };
        match self {
            Self::Refreshed => "Refreshed".to_owned(),
            Self::Unchanged => "Unchanged".to_owned(),
            Self::Empty => "Empty: nothing in the project is public".to_owned(),
            Self::RefreshFailed(reason) => with_reason("Refresh failed", reason),
            Self::RefreshRefused(reason) => with_reason("Refresh refused", reason),
            Self::RefreshRunning => "Refresh running".to_owned(),
            Self::RefreshInterrupted { restart } => interrupted("Refresh", restart),
            Self::RefreshNotStarted(Some("not_allowlisted")) => "Refresh not started: not on the allowlist".to_owned(),
            Self::RefreshNotStarted(reason) => with_reason("Refresh not started", reason),
            Self::Withdrawn => "Removed from the Access Area".to_owned(),
            Self::RemovalFailed(reason) => with_reason("Removal failed", reason),
            Self::NightlyRun { minutes } => format!("Nightly run, {minutes} min"),
            Self::NightlyRunRunning => "Nightly run running".to_owned(),
            Self::NightlyRunInterrupted { restart } => interrupted("Nightly run", restart),
            Self::Override(Change::Added { server }) => format!("Override: added from {server}"),
            Self::Override(Change::Removed) => "Override: removed from the allowlist".to_owned(),
            Self::Override(Change::Moved { from, to }) => format!("Override: {from} › {to}"),
            Self::Override(Change::Unknown) => "Override".to_owned(),
        }
    }

    /// Whether the row is a failure, a refusal or an interruption, shown in the danger colour
    /// beside the words that say so.
    #[must_use]
    pub fn is_danger(self) -> bool {
        matches!(
            self,
            Self::RefreshFailed(_)
                | Self::RefreshRefused(_)
                | Self::RefreshInterrupted { .. }
                | Self::RefreshNotStarted(_)
                | Self::RemovalFailed(_)
                | Self::NightlyRunInterrupted { .. }
        )
    }
}

/// The table of `entries`, named `caption`: When (UTC), Project, What happened, By.
pub(crate) fn entries_table(caption: &str, entries: &[Entry<'_>]) -> Markup {
    let head = html! {
        tr {
            (table_head_cell("When (UTC)"))
            (table_head_cell("Project"))
            (table_head_cell("What happened"))
            (table_head_cell("By"))
        }
    };
    let body = html! {
        @for entry in entries {
            tr {
                (table_cell(when_cell(entry.when, entry.datetime)))
                (table_cell(project_cell(entry.project)))
                (table_cell(what_cell(entry.what)))
                (table_cell(by_cell(entry.by)))
            }
        }
    };
    html! {
        (table(caption).head(head).body(body))
    }
}

fn when_cell(when: &str, datetime: &str) -> Markup {
    html! {
        time class=(MUTED) datetime=(datetime) { (when) }
    }
}

/// An empty cell: a dash to see, "None" to hear.
fn none_cell() -> Markup {
    html! {
        span class=(MUTED) aria-hidden="true" { "—" }
        span class="sr-only" { "None" }
    }
}

fn project_cell(project: Option<&str>) -> Markup {
    match project {
        Some(project) => html! {
            span class="font-mono" { (project) }
        },
        None => none_cell(),
    }
}

fn what_cell(what: What<'_>) -> Markup {
    let phrase = what.phrase();
    html! {
        @if what.is_danger() {
            span class="text-danger-700" { (phrase) }
        } @else { (phrase) }
    }
}

fn by_cell(by: By<'_>) -> Markup {
    let shown = match by {
        By::Member(name) => name,
        By::RemovedAccount => "A removed account",
        By::NameUnavailable => "Name unavailable",
        By::NightlyRun => "Nightly run",
        By::BridgeStart => "Bridge start",
        By::Operator => "Operator",
        By::Nobody => return none_cell(),
    };
    html! {
        (shown)
    }
}

/// The one muted line that stands where there is no history to show.
pub(crate) fn no_history_line(why: NoHistory) -> Markup {
    match why {
        NoHistory::Unavailable => html! {
            p class={ "text-sm " (MUTED) } { "History unavailable." }
        },
        NoHistory::NotKept => html! {
            p class={ "text-sm " (MUTED) } {
                "No history is kept: "
                code { "EDITOR_DB_DIR" }
                " is unset."
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_each_event_reads_as_its_phrase_and_failures_refusals_and_interruptions_are_danger() {
        for (what, phrase, danger) in [
            (What::Refreshed, "Refreshed", false),
            (What::Unchanged, "Unchanged", false),
            (What::RefreshFailed(Some("unreachable")), "Refresh failed: unreachable", true),
            (What::RefreshFailed(None), "Refresh failed", true),
            (
                What::RefreshFailed(Some("no-space")),
                "Refresh failed: not enough free space",
                true,
            ),
            (
                What::RefreshFailed(Some("files-too-large")),
                "Refresh failed: files too large",
                true,
            ),
            (
                What::RefreshRefused(Some("public-guard")),
                "Refresh refused: public guard",
                true,
            ),
            (What::RefreshRunning, "Refresh running", false),
            (
                What::RefreshInterrupted { restart: true },
                "Refresh interrupted by a restart",
                true,
            ),
            (What::RefreshInterrupted { restart: false }, "Refresh interrupted", true),
            (
                What::RefreshNotStarted(Some("lock_held")),
                "Refresh not started: lock held",
                true,
            ),
            (
                What::RefreshNotStarted(Some("not_allowlisted")),
                "Refresh not started: not on the allowlist",
                true,
            ),
            (
                What::RefreshNotStarted(Some("no_space")),
                "Refresh not started: not enough free space",
                true,
            ),
            (What::Withdrawn, "Removed from the Access Area", false),
            (What::RemovalFailed(Some("store")), "Removal failed: store", true),
            (What::NightlyRun { minutes: 9 }, "Nightly run, 9 min", false),
            (What::NightlyRunRunning, "Nightly run running", false),
            (
                What::NightlyRunInterrupted { restart: true },
                "Nightly run interrupted by a restart",
                true,
            ),
            (
                What::Override(Change::Added { server: "rdu-31" }),
                "Override: added from rdu-31",
                false,
            ),
            (What::Override(Change::Removed), "Override: removed from the allowlist", false),
            (
                What::Override(Change::Moved { from: "stage", to: "rdu-31" }),
                "Override: stage › rdu-31",
                false,
            ),
        ] {
            assert_eq!(what.phrase(), phrase, "{what:?}");
            assert_eq!(what.is_danger(), danger, "{what:?}");
        }
    }

    fn entry(what: What<'static>, by: By<'static>) -> Entry<'static> {
        Entry {
            when: "2026-12-15 06:09",
            datetime: "2026-12-15T06:09:00Z",
            project: Some("083C"),
            what,
            by,
        }
    }

    #[test]
    fn test_the_table_has_four_columns_and_a_danger_row_in_words_and_colour() {
        let out = entries_table(
            "Recent activity",
            &[
                entry(What::RefreshFailed(Some("unreachable")), By::NightlyRun),
                Entry {
                    project: None,
                    ..entry(What::NightlyRun { minutes: 9 }, By::NightlyRun)
                },
                entry(What::Unchanged, By::Member("Jonas Frei")),
            ],
        )
        .into_string();
        let heads: Vec<&str> = out
            .split(r#"scope="col">"#)
            .skip(1)
            .map(|rest| &rest[..rest.find("</th>").unwrap()])
            .collect();
        assert_eq!(heads, ["When (UTC)", "Project", "What happened", "By"]);
        assert!(out.contains(r#"<caption class="sr-only">Recent activity</caption>"#), "{out}");
        assert!(
            out.contains(concat!(
                r#"<td class="data-table-cell"><time class="text-neutral-600" datetime="2026-12-15T06:09:00Z">"#,
                r#"2026-12-15 06:09</time></td>"#,
                r#"<td class="data-table-cell"><span class="font-mono">083C</span></td>"#,
                r#"<td class="data-table-cell"><span class="text-danger-700">Refresh failed: unreachable</span></td>"#,
                r#"<td class="data-table-cell">Nightly run</td>"#
            )),
            "{out}"
        );
        assert!(
            out.contains(concat!(
                r#"<td class="data-table-cell">"#,
                r#"<span class="text-neutral-600" aria-hidden="true">—</span><span class="sr-only">None</span></td>"#,
                r#"<td class="data-table-cell">Nightly run, 9 min</td>"#
            )),
            "a row without a project shows a dash, read as none: {out}"
        );
        assert!(out.contains(r#"<td class="data-table-cell">Jonas Frei</td>"#), "{out}");
    }

    #[test]
    fn test_by_reads_the_name_or_who_else_started_it() {
        for (by, shown) in [
            (By::RemovedAccount, "A removed account"),
            (By::NameUnavailable, "Name unavailable"),
            (By::NightlyRun, "Nightly run"),
            (By::BridgeStart, "Bridge start"),
            (By::Operator, "Operator"),
        ] {
            let out = entries_table("History", &[entry(What::Refreshed, by)]).into_string();
            assert!(out.contains(&format!(r#"<td class="data-table-cell">{shown}</td>"#)), "{out}");
        }
    }

    #[test]
    fn test_a_row_started_by_no_one_shows_a_dash_read_as_none() {
        let out = entries_table("History", &[entry(What::Withdrawn, By::Nobody)]).into_string();
        assert!(
            out.contains(concat!(
                r#"<td class="data-table-cell">"#,
                r#"<span class="text-neutral-600" aria-hidden="true">—</span><span class="sr-only">None</span></td></tr>"#
            )),
            "{out}"
        );
    }

    #[test]
    fn test_a_members_name_is_escaped() {
        let out = entries_table("History", &[entry(What::Refreshed, By::Member("<b>Lea</b>"))]).into_string();
        assert!(!out.contains("<b>Lea</b>"), "{out}");
    }

    const HISTORY_FRAME: Frame<'static> = Frame { path: "/vre-bridge/history", ..crate::FRAME };

    fn listing<'a>(projects: &'a [String], entries: &'a [Entry<'a>], older: Option<&'a str>) -> Listing<'a> {
        Listing { projects, entries, older }
    }

    #[test]
    fn test_the_history_page_has_one_h1_its_title_as_the_tables_caption_and_history_current_in_the_nav() {
        for (project, title) in [(None, "History"), (Some("0803"), "History: 0803")] {
            let out = page(&HISTORY_FRAME, project, Ok(listing(&[], &[], None)), None).into_string();
            assert!(out.contains(&format!("<title>{title} — DaSCH VRE Bridge</title>")), "{out}");
            assert_eq!(out.matches("<h1").count(), 1, "{out}");
            assert!(out.contains(&format!(">{title}</h1>")), "{out}");
            assert!(out.contains(&format!(r#"<caption class="sr-only">{title}</caption>"#)), "{out}");
            assert_eq!(out.matches(r#"aria-current="page""#).count(), 1, "{out}");
            assert!(out.contains(r#"aria-current="page">History</a>"#), "{out}");
        }
    }

    #[test]
    fn test_the_filter_offers_all_projects_and_each_project_with_the_current_one_selected() {
        let projects = ["0803".to_owned(), "0854".to_owned()];
        let out = page(&HISTORY_FRAME, Some("0854"), Ok(listing(&projects, &[], None)), None).into_string();
        assert!(
            out.contains(r#"<form class="flex items-center gap-2" method="get" action="/vre-bridge/history">"#),
            "{out}"
        );
        assert!(
            out.contains(r#"<label class="field-label sr-only" for="project">Project</label>"#),
            "{out}"
        );
        assert!(
            out.contains(concat!(
                r#"<option value="">All projects</option>"#,
                r#"<option value="0803">0803</option>"#,
                r#"<option value="0854" selected>0854</option>"#
            )),
            "{out}"
        );
        assert!(out.contains(">Filter</button>"), "{out}");
        let all = page(&HISTORY_FRAME, None, Ok(listing(&projects, &[], None)), None).into_string();
        assert!(all.contains(r#"<option value="" selected>All projects</option>"#), "{all}");
    }

    #[test]
    fn test_the_pager_is_one_link_to_older_entries_only_when_there_are_some() {
        let older = "/vre-bridge/history?project=0803&page=2";
        let out = page(&HISTORY_FRAME, Some("0803"), Ok(listing(&[], &[], Some(older))), None).into_string();
        assert!(
            out.contains(concat!(
                r#"<nav class="flex justify-end" aria-label="History pages">"#,
                r#"<a href="/vre-bridge/history?project=0803&amp;page=2" class="link ">Older entries</a></nav>"#
            )),
            "{out}"
        );
        let last = page(&HISTORY_FRAME, None, Ok(listing(&[], &[], None)), None).into_string();
        assert!(!last.contains("Older entries"), "{last}");
        assert!(!last.contains("History pages"), "{last}");
    }

    #[test]
    fn test_without_a_history_the_page_is_its_h1_and_one_muted_line() {
        for (why, line) in [
            (NoHistory::Unavailable, "History unavailable."),
            (NoHistory::NotKept, "No history is kept: <code>EDITOR_DB_DIR</code> is unset."),
        ] {
            let out = page(&HISTORY_FRAME, None, Err(why), None).into_string();
            assert_eq!(out.matches("<h1").count(), 1, "{out}");
            assert!(out.contains(">History</h1>"), "{out}");
            assert!(out.contains(line), "{out}");
            assert!(!out.contains("<form class=\"flex items-center"), "{out}");
            assert!(!out.contains("<table"), "{out}");
            assert!(out.contains(r#"aria-current="page">History</a>"#), "{out}");
        }
    }
}
