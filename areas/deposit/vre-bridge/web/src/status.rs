//! The status page, `GET /vre-bridge`: an active bridge's summary row, what runs now and its
//! projects, or the inactive page with its reason.

use maud::{html, Markup};
use mosaic_tiles::alert::{alert, AlertVariant};
use mosaic_tiles::button::{button, ButtonSize, ButtonType, ButtonVariant};
use mosaic_tiles::link::link;
use mosaic_tiles::table::{table, table_cell, table_head_cell};

use crate::history::{entries_table, no_history_line, reason_words, Entry, NoHistory};
use crate::overrides::{banner, Drift};
use crate::{refresh_href, render, Frame, H1, H2, HISTORY_HREF, MUTED};

/// What the status page shows.
#[derive(Debug, Clone)]
#[expect(clippy::large_enum_variant, reason = "one value per page render")]
pub enum Status<'a> {
    Active {
        /// `None` only past the clock's range, when no next run can be computed.
        next_run: Option<NextRun<'a>>,
        storage: Storage,
        /// While something runs, no row has a Refresh button.
        running: Option<Running<'a>>,
        /// Why a member's refresh did not start, from the redirect after it.
        notice: Option<Notice<'a>>,
        /// The projects still outdated since the refresh at start was skipped; empty shows nothing.
        skipped_at_start: &'a [String],
        /// One row per allowlisted project, in allowlist order.
        projects: &'a [ProjectRow<'a>],
        /// The shortcode directories the allowlist no longer names, sorted.
        pending_removal: &'a [String],
        /// The latest entries, newest first, or why there are none to show.
        history: Result<&'a [Entry<'a>], NoHistory>,
        /// How the effective allowlist differs from the environment's, when it does.
        drift: Option<Drift<'a>>,
    },
    /// The reason as the page may show it: the variable and a fixed cause, no path or error.
    Inactive { reason: &'a str },
}

/// The next nightly run, written by the caller.
#[derive(Debug, Clone, Copy)]
pub struct NextRun<'a> {
    /// `2026-12-16 06:00`, in UTC: the information.
    pub utc: &'a str,
    /// `07:00 Europe/Zurich`: a convenience, shown on hover and read by a screen reader.
    pub local: &'a str,
}

/// The storage bar: the file system of `sync` and `media` with the smaller free fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    Used {
        used: u64,
        total: u64,
    },
    /// The free space of `sync` or `media` could not be read.
    Unreadable,
}

/// What runs now in this process.
#[derive(Debug, Clone, Copy)]
pub enum Running<'a> {
    /// A nightly run since `since` (`06:00`, UTC), at `project` while it refreshes one.
    Nightly { since: &'a str, project: Option<&'a str> },
    /// The refresh at the bridge's start since `since`, at `project` while it refreshes one.
    Start { since: &'a str, project: Option<&'a str> },
    /// A member's refresh of `project` since `since` (`10:42`, UTC), started by `name`.
    Page { since: &'a str, project: &'a str, name: &'a str },
}

/// Why a member's refresh did not start; `project` only when it is a shortcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice<'a> {
    /// A nightly run or another refresh holds the lock.
    LockHeld { project: Option<&'a str> },
    /// The project is not on the allowlist.
    NotAllowlisted { project: Option<&'a str> },
    /// The free space is below what the project's last write took.
    NoSpace { project: Option<&'a str> },
    /// The refresh could not start: the bridge could not take its lock.
    Failed { project: Option<&'a str> },
}

impl Notice<'_> {
    fn line(self) -> String {
        let of = |project: Option<&str>| project.map(|project| format!(" of {project}")).unwrap_or_default();
        match self {
            Self::LockHeld { project } => {
                format!(
                    "Refresh{} not started: a nightly run or another refresh is running.",
                    of(project)
                )
            }
            Self::NotAllowlisted { project } => {
                format!("Refresh{} not started: it is not on the allowlist.", of(project))
            }
            Self::NoSpace { project } => format!(
                "Refresh{} not started: there is not enough free space for a new copy of the project. \
                 Replaced copies are deleted about an hour after a refresh; try again later.",
                of(project)
            ),
            Self::Failed { project } => format!(
                "Refresh{} could not start. Try again in a minute; if it fails again, the operator finds the \
                 cause in the log.",
                of(project)
            ),
        }
    }
}

/// One allowlisted project's row.
#[derive(Debug, Clone, Copy)]
pub struct ProjectRow<'a> {
    pub shortcode: &'a str,
    /// The effective allowlist's server id.
    pub server: &'a str,
    pub state: State,
    /// Shown beneath the state; only a failure or a refusal is.
    pub last_refresh: Option<LastRefresh<'a>>,
    /// The last write of what is online; `None` reads "Never".
    pub last_updated: Option<Updated<'a>>,
    pub size: Size,
    pub left_out: LeftOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Online,
    Offline,
    Empty,
    Refreshing,
    Unreadable,
}

/// A refresh that did not take the project, with its reason as the outcome line writes it
/// (`unreachable`, `public-guard`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LastRefresh<'a> {
    Failed(&'a str),
    Refused(&'a str),
}

impl LastRefresh<'_> {
    fn verb(self) -> &'static str {
        match self {
            Self::Failed(_) => "failed",
            Self::Refused(_) => "refused",
        }
    }

    /// The projects table's line: "Last refresh failed: unreachable".
    fn last_line(self) -> String {
        let (Self::Failed(reason) | Self::Refused(reason)) = self;
        format!("Last refresh {}: {}", self.verb(), reason_words(reason))
    }
}

/// A time shown relative to now; the exact one is shown on hover and read by a screen reader.
#[derive(Debug, Clone, Copy)]
pub struct Updated<'a> {
    /// How long ago, in seconds; a time ahead of now counts as 0.
    pub ago_secs: u64,
    /// `2026-12-15 06:05 UTC`.
    pub utc: &'a str,
    /// `2026-12-15T06:05:00Z`, for `<time datetime>`.
    pub datetime: &'a str,
}

/// What a project has online, `sync` and `media` together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// Nothing is online.
    None,
    /// Online, but not measured since the start.
    NotMeasured,
    Bytes(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOut {
    NothingOnline,
    NotKnown,
    Counted { resources: u64, values: u64 },
}

/// The status page; titled "Status" whether the bridge is active or not.
#[must_use]
pub fn page(frame: &Frame<'_>, status: Status<'_>) -> Markup {
    let content = match status {
        Status::Active {
            next_run,
            storage,
            running,
            notice,
            skipped_at_start,
            projects,
            pending_removal,
            history,
            drift,
        } => active(
            next_run,
            storage,
            running,
            notice,
            skipped_at_start,
            projects,
            pending_removal,
            history,
            drift,
        ),
        Status::Inactive { reason } => inactive(reason),
    };
    render(frame, "Status", frame.nav(), content)
}

#[allow(clippy::too_many_arguments)]
fn active(
    next_run: Option<NextRun<'_>>,
    storage: Storage,
    running: Option<Running<'_>>,
    notice: Option<Notice<'_>>,
    skipped_at_start: &[String],
    projects: &[ProjectRow<'_>],
    pending_removal: &[String],
    history: Result<&[Entry<'_>], NoHistory>,
    drift: Option<Drift<'_>>,
) -> Markup {
    html! {
        div class="flex flex-col gap-12 py-12" {
            div class="flex flex-col gap-4" {
                h1 class=(H1) { "Status" }
                div class="flex flex-wrap items-center gap-x-10 gap-y-2 text-sm text-neutral-700" {
                    span class="inline-flex items-center gap-2" {
                        span class="size-2 rounded-full bg-success-600" aria-hidden="true" {}
                        "Active"
                    }
                    @if let Some(next) = next_run {
                        span title=(next.local) {
                            "Next run "
                            (next.utc)
                            " UTC"
                            span class="sr-only" { " (" (next.local) ")" }
                        }
                    }
                    (storage_bar(storage))
                }
            }
            @if let Some(notice) = notice {
                (alert(notice.line()).variant(AlertVariant::Info).class("!mb-0"))
            }
            @if let Some(running) = running {
                ({
                    alert(running_line(running))
                        .variant(AlertVariant::Info)
                        .class("!mb-0")
                })
            }
            @if !skipped_at_start.is_empty() {
                ({
                    alert(skipped_line(skipped_at_start))
                        .variant(AlertVariant::Warning)
                        .class("!mb-0")
                })
            }
            @if let Some(drift) = drift { (banner(drift)) }
            section class="flex flex-col gap-3" aria-labelledby="projects-h" {
                h2 id="projects-h" class=(H2) { "Projects" }
                (projects_table(projects, running.is_none()))
                @for shortcode in pending_removal {
                    p class={ "text-sm " (MUTED) } {
                        (shortcode)
                        " is no longer allowlisted; its data is being removed."
                    }
                }
            }
            (recent_activity(history))
        }
    }
}

/// The latest entries with a link to the rest, "Nothing yet." for an empty history, or the line
/// saying why there is none.
fn recent_activity(history: Result<&[Entry<'_>], NoHistory>) -> Markup {
    let entries = match history {
        Ok(entries) => entries,
        Err(why) => return no_history_line(why),
    };
    html! {
        section class="flex flex-col gap-3" aria-labelledby="recent-h" {
            div class="flex flex-wrap items-baseline justify-between gap-4" {
                h2 id="recent-h" class=(H2) { "Recent activity" }
                (link("All history", HISTORY_HREF))
            }
            @if entries.is_empty() {
                p class={ "text-sm " (MUTED) } { "Nothing yet." }
            } @else { (entries_table("Recent activity", entries)) }
        }
    }
}

/// Below this share of free space the storage bar takes the warning tint; the suggested alert in
/// `docs/src/vre-bridge/operations.md` uses the same threshold.
const LOW_FREE_PERCENT: u128 = 20;

/// The bar beside its text, hidden from assistive technology since the text says it all. Under
/// [`LOW_FREE_PERCENT`] free the bar is tinted as a warning and the text says so with the free
/// share, so the state is not carried by colour alone. Its fill's width is an inline style: it is
/// data, not a class.
fn storage_bar(storage: Storage) -> Markup {
    let Storage::Used { used: used_bytes, total: total_bytes } = storage else {
        return html! {
            span { "Storage unreadable" }
        };
    };
    let (used, total) = (u128::from(used_bytes.min(total_bytes)), u128::from(total_bytes));
    let low = (total - used) * 100 < total * LOW_FREE_PERCENT;
    let mut text = format!("{} of {} used", binary_bytes(used_bytes), binary_bytes(total_bytes));
    if low {
        let free_percent = ((total - used) * 100).checked_div(total).unwrap_or(0);
        text.push_str(&format!(", low: {free_percent} % free"));
    }
    let fill = if low { "bg-warning-600" } else { "bg-neutral-600" };
    let width = format!("width: {}%", (used * 100 + total / 2).checked_div(total).unwrap_or(0));
    html! {
        span class="inline-flex flex-wrap items-center gap-3" {
            span
                class="block shrink-0 w-40 h-1.5 overflow-hidden rounded-full bg-neutral-200"
                aria-hidden="true"
            {
                span class={ "block h-full " (fill) } style=(width) {}
            }
            span { (text) }
        }
    }
}

fn skipped_line(projects: &[String]) -> String {
    let them = if projects.len() == 1 {
        "the project"
    } else {
        "these projects"
    };
    format!(
        "The refresh at the bridge's start was skipped, because the last three did not finish. The published data of \
         {} may be out of step with the running version. Refresh {them} below, or wait for the nightly run.",
        projects.join(", ")
    )
}

/// What runs, and that Refresh is available again when it ends.
fn running_line(running: Running<'_>) -> String {
    let what = match running {
        Running::Nightly { since, project: Some(project) } => {
            format!("Nightly run since {since} UTC, now at {project}.")
        }
        Running::Nightly { since, project: None } => format!("Nightly run since {since} UTC."),
        Running::Start { since, project: Some(project) } => {
            format!("Refresh after the bridge's start, running since {since} UTC, now at {project}.")
        }
        Running::Start { since, project: None } => {
            format!("Refresh after the bridge's start, running since {since} UTC.")
        }
        Running::Page { since, project, name } => format!("Refreshing {project} since {since} UTC ({name})."),
    };
    format!("{what} Refresh is available again when it ends.")
}

/// The projects, each with a Refresh button when `refresh` (nothing runs).
fn projects_table(projects: &[ProjectRow<'_>], refresh: bool) -> Markup {
    let actions = html! {
        span class="sr-only" { "Actions" }
    };
    let head = html! {
        tr {
            (table_head_cell("Project"))
            (table_head_cell("Server"))
            (table_head_cell("State"))
            (table_head_cell("Last updated"))
            (table_head_cell("Size"))
            (table_head_cell("Left out"))
            (table_head_cell(actions))
        }
    };
    let body = html! {
        @for row in projects {
            tr {
                th class="data-table-cell font-normal text-left" scope="row" {
                    span class="font-mono" { (row.shortcode) }
                }
                (table_cell(row.server))
                (table_cell(state_cell(row)))
                (table_cell(updated_cell(row)))
                (table_cell(size_cell(row.size)))
                (table_cell(left_out_cell(row.left_out)))
                @if refresh { (table_cell(refresh_form(row.shortcode))) } @else { (table_cell("")) }
            }
        }
    };
    html! {
        (table("Projects").head(head).body(body).align_middle())
    }
}

/// A project's Refresh button: a form that posts to its refresh route, named with the shortcode.
fn refresh_form(shortcode: &str) -> Markup {
    let submit = button("Refresh")
        .button_type(ButtonType::Submit)
        .variant(ButtonVariant::Secondary)
        .size(ButtonSize::Compact)
        .aria_label(format!("Refresh {shortcode}"));
    html! {
        form method="post" action=(refresh_href(shortcode)) { (submit) }
    }
}

fn state_cell(row: &ProjectRow<'_>) -> Markup {
    let (word, dot, text) = match row.state {
        State::Online => ("Online", "bg-success-600", "text-neutral-900"),
        State::Offline => ("Offline", "bg-neutral-400", "text-neutral-900"),
        State::Empty => ("Empty", "bg-neutral-400", "text-neutral-900"),
        State::Refreshing => ("Refreshing", "bg-primary-600", "text-neutral-900"),
        State::Unreadable => ("Unreadable", "bg-danger-600", "text-danger-700"),
    };
    html! {
        div class="flex flex-col gap-0.5" {
            span class={ "inline-flex items-center gap-2 " (text) } {
                span class={ "size-2 rounded-full " (dot) } aria-hidden="true" {}
                (word)
            }
            @if row.state == State::Empty {
                span class="text-sm text-neutral-600" { "Nothing in the project is public" }
            }
            @if let Some(last) = row.last_refresh {
                span class="text-sm text-danger-700" { (last.last_line()) }
            }
        }
    }
}

fn updated_cell(row: &ProjectRow<'_>) -> Markup {
    match row.last_updated {
        Some(updated) => html! {
            time datetime=(updated.datetime) title=(updated.utc) {
                (relative(updated.ago_secs))
                span class="sr-only" { " (" (updated.utc) ")" }
            }
        },
        None if row.state == State::Empty => html! {
            span class=(MUTED) { "Nothing online" }
        },
        None => html! {
            span class=(MUTED) { "Never" }
        },
    }
}

fn size_cell(size: Size) -> Markup {
    match size {
        Size::Bytes(bytes) => html! {
            (binary_bytes(bytes))
        },
        Size::None => html! {
            span class=(MUTED) { "None" }
        },
        Size::NotMeasured => html! {
            span class=(MUTED) { "Not measured" }
        },
    }
}

fn left_out_cell(left_out: LeftOut) -> Markup {
    let counted = |n: u64, what: &str| match n {
        0 => None,
        1 => Some(format!("1 {what}")),
        n => Some(format!("{n} {what}s")),
    };
    match left_out {
        LeftOut::NothingOnline => html! {
            span class=(MUTED) { "Nothing online" }
        },
        LeftOut::NotKnown => html! {
            span class=(MUTED) { "Not known" }
        },
        LeftOut::Counted { resources: 0, values: 0 } => html! {
            span class=(MUTED) { "None" }
        },
        LeftOut::Counted { resources, values } => {
            let parts: Vec<String> = [counted(resources, "resource"), counted(values, "value")]
                .into_iter()
                .flatten()
                .collect();
            html! {
                (parts.join(", "))
            }
        }
    }
}

/// How long ago, in whole units rounded down: "just now" under a minute, then minutes, hours
/// and days.
#[must_use]
pub fn relative(ago_secs: u64) -> String {
    let (n, unit) = match ago_secs {
        0..60 => return "just now".to_owned(),
        60..3_600 => (ago_secs / 60, "minute"),
        3_600..86_400 => (ago_secs / 3_600, "hour"),
        _ => (ago_secs / 86_400, "day"),
    };
    let plural = if n == 1 { "" } else { "s" };
    format!("{n} {unit}{plural} ago")
}

/// Bytes in binary units to three significant digits: "17 B", "252 MiB", "2.24 GiB".
#[must_use]
pub fn binary_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    // Display only: three significant digits are far inside an f64's precision.
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    // The thresholds are the values that round up to the next unit or decimal place.
    while value >= 1023.5 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let decimals = if value >= 99.95 {
        0
    } else if value >= 9.995 {
        1
    } else {
        2
    };
    format!("{value:.decimals$} {}", UNITS[unit])
}

fn inactive(reason: &str) -> Markup {
    html! {
        div class="flex flex-col gap-3 max-w-2xl py-12" {
            h1 class=(H1) { "The bridge is inactive" }
            p class="font-mono text-sm text-neutral-700 break-words" { (reason) }
            p class="mt-3" { (link("View history", HISTORY_HREF)) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FRAME;

    const NEXT: NextRun<'static> = NextRun { utc: "2026-12-16 06:00", local: "07:00 Europe/Zurich" };

    const ONLINE: ProjectRow<'static> = ProjectRow {
        shortcode: "0803",
        server: "stage",
        state: State::Online,
        last_refresh: None,
        last_updated: Some(Updated {
            ago_secs: 4 * 3_600,
            utc: "2026-12-15 06:05 UTC",
            datetime: "2026-12-15T06:05:00Z",
        }),
        size: Size::Bytes(2_405_181_686),
        left_out: LeftOut::Counted { resources: 0, values: 0 },
    };

    fn active_page(projects: &[ProjectRow<'_>], running: Option<Running<'_>>, pending: &[String]) -> String {
        let status = Status::Active {
            next_run: Some(NEXT),
            storage: Storage::Used { used: 38, total: 100 },
            running,
            notice: None,
            skipped_at_start: &[],
            projects,
            pending_removal: pending,
            history: Ok(&[]),
            drift: None,
        };
        page(&FRAME, status).into_string()
    }

    fn with_history(history: Result<&[Entry<'_>], NoHistory>) -> String {
        let status = Status::Active {
            next_run: Some(NEXT),
            storage: Storage::Unreadable,
            running: None,
            notice: None,
            skipped_at_start: &[],
            projects: &[],
            pending_removal: &[],
            history,
            drift: None,
        };
        page(&FRAME, status).into_string()
    }

    #[test]
    fn test_without_a_history_one_muted_line_stands_for_recent_activity() {
        for (why, line) in [
            (NoHistory::Unavailable, "History unavailable."),
            (NoHistory::NotKept, "No history is kept: <code>EDITOR_DB_DIR</code> is unset."),
        ] {
            let out = with_history(Err(why));
            assert!(out.contains(line), "{out}");
            assert!(!out.contains("Recent activity"), "{out}");
            assert!(!out.contains("All history"), "{out}");
        }
    }

    #[test]
    fn test_recent_activity_is_a_table_headed_with_a_link_to_all_history() {
        use crate::history::{By, What};

        let entries = [Entry {
            when: "2026-12-15 09:58",
            datetime: "2026-12-15T09:58:00Z",
            project: Some("081C"),
            what: What::Unchanged,
            by: By::Member("Jonas Frei"),
        }];
        let out = with_history(Ok(&entries));
        assert!(out.contains(r#"<h2 id="recent-h""#), "{out}");
        assert!(out.contains(">Recent activity</h2>"), "{out}");
        assert!(
            out.contains(r#"<a href="/vre-bridge/history" class="link ">All history</a>"#),
            "{out}"
        );
        assert!(out.contains(r#"<caption class="sr-only">Recent activity</caption>"#), "{out}");
        assert!(out.contains("Jonas Frei"), "{out}");
        let empty = with_history(Ok(&[]));
        assert!(empty.contains(">Recent activity</h2>"), "{empty}");
        assert!(empty.contains(">Nothing yet.</p>"), "{empty}");
        assert!(
            !empty.contains(">Recent activity</caption>"),
            "no table without entries: {empty}"
        );
        assert!(!empty.contains("History unavailable"), "{empty}");
    }

    #[test]
    fn test_active_page_has_one_h1_the_state_and_the_next_run() {
        let out = active_page(&[], None, &[]);
        assert!(out.contains("<title>Status — DaSCH VRE Bridge</title>"), "{out}");
        assert_eq!(out.matches("<h1").count(), 1, "{out}");
        assert!(out.contains(">Status</h1>"), "{out}");
        assert!(out.contains("Active"), "{out}");
        assert!(
            out.contains(concat!(
                r#"<span title="07:00 Europe/Zurich">Next run 2026-12-16 06:00 UTC"#,
                r#"<span class="sr-only"> (07:00 Europe/Zurich)</span></span>"#
            )),
            "{out}"
        );
        assert!(out.contains(r#"aria-current="page">Status</a>"#), "{out}");
    }

    #[test]
    fn test_left_out_is_counted_in_words_none_or_not_known() {
        let counted = |resources, values| LeftOut::Counted { resources, values };
        for (left_out, shown) in [
            (counted(0, 0), r#"<span class="text-neutral-600">None</span>"#),
            (counted(1, 0), "1 resource"),
            (counted(0, 1), "1 value"),
            (counted(2, 0), "2 resources"),
            (counted(0, 5), "5 values"),
            (counted(1, 1), "1 resource, 1 value"),
            (counted(2, 5), "2 resources, 5 values"),
            (LeftOut::NotKnown, r#"<span class="text-neutral-600">Not known</span>"#),
        ] {
            let out = active_page(&[ProjectRow { left_out, ..ONLINE }], None, &[]);
            assert!(
                out.contains(&format!(r#"2.24 GiB</td><td class="data-table-cell">{shown}</td>"#)),
                "{left_out:?}: {out}"
            );
        }
        let offline = ProjectRow { left_out: LeftOut::NothingOnline, ..ONLINE };
        let out = active_page(&[offline], None, &[]);
        assert!(
            out.contains(r#"<td class="data-table-cell"><span class="text-neutral-600">Nothing online</span></td>"#),
            "{out}"
        );
    }

    #[test]
    fn test_active_page_without_a_next_run_omits_it() {
        let status = Status::Active {
            next_run: None,
            storage: Storage::Unreadable,
            running: None,
            notice: None,
            skipped_at_start: &[],
            projects: &[],
            pending_removal: &[],
            history: Ok(&[]),
            drift: None,
        };
        let out = page(&FRAME, status).into_string();
        assert!(!out.contains("Next run"), "{out}");
    }

    fn with_storage(storage: Storage) -> String {
        let status = Status::Active {
            next_run: Some(NEXT),
            storage,
            running: None,
            notice: None,
            skipped_at_start: &[],
            projects: &[],
            pending_removal: &[],
            history: Ok(&[]),
            drift: None,
        };
        page(&FRAME, status).into_string()
    }

    #[test]
    fn test_the_storage_bar_is_hidden_from_assistive_technology_beside_its_text() {
        let gib = 1_073_741_824;
        let out = with_storage(Storage::Used { used: 4_080_218_931, total: 10 * gib });
        assert!(
            out.contains(concat!(
                r#"bg-neutral-200" aria-hidden="true">"#,
                r#"<span class="block h-full bg-neutral-600" style="width: 38%"></span></span>"#,
                "<span>3.80 GiB of 10.0 GiB used</span>"
            )),
            "{out}"
        );
        assert!(!out.contains("role=\"img\""), "{out}");
        assert!(!out.contains("aria-label=\"3.80"), "the text is read once: {out}");
        assert!(!out.contains("Storage unreadable"), "{out}");
    }

    #[test]
    fn test_the_storage_bar_is_tinted_and_its_text_says_low_under_20_percent_free() {
        let at_20 = with_storage(Storage::Used { used: 80, total: 100 });
        assert!(at_20.contains("bg-neutral-600"), "{at_20}");
        assert!(!at_20.contains("bg-warning-600"), "{at_20}");
        assert!(at_20.contains("<span>80 B of 100 B used</span>"), "{at_20}");
        let under_20 = with_storage(Storage::Used { used: 81, total: 100 });
        assert!(
            under_20.contains(r#"<span class="block h-full bg-warning-600" style="width: 81%"></span>"#),
            "{under_20}"
        );
        assert!(
            under_20.contains("<span>81 B of 100 B used, low: 19 % free</span>"),
            "{under_20}"
        );
    }

    #[test]
    fn test_unreadable_storage_is_text_in_place_of_the_bar() {
        let out = with_storage(Storage::Unreadable);
        assert!(out.contains("<span>Storage unreadable</span>"), "{out}");
        assert!(!out.contains(r#"aria-hidden="true"><span class="block h-full"#), "{out}");
        assert!(out.contains("Next run"), "the rest renders: {out}");
    }

    #[test]
    fn test_inactive_page_shows_the_reason_and_no_summary_row() {
        let reason = "EDITOR_VRE_BRIDGE_TIME_ZONE is not valid; the log names the cause";
        let out = page(&FRAME, Status::Inactive { reason }).into_string();
        assert!(out.contains("<title>Status — DaSCH VRE Bridge</title>"), "{out}");
        assert_eq!(out.matches("<h1").count(), 1, "{out}");
        assert!(out.contains(">The bridge is inactive</h1>"), "{out}");
        assert!(out.contains(reason), "{out}");
        assert!(!out.contains("Active"), "{out}");
        assert!(!out.contains("Next run"), "{out}");
        assert!(!out.contains("<table"), "{out}");
        assert!(!out.contains(r#"role="img""#), "{out}");
        assert!(!out.contains("Recent activity"), "{out}");
        assert!(
            out.contains(r#"<a href="/vre-bridge/history" class="link ">View history</a>"#),
            "{out}"
        );
    }

    #[test]
    fn test_the_reason_is_escaped() {
        let out = page(&FRAME, Status::Inactive { reason: "<script>alert(1)</script>" }).into_string();
        assert!(!out.contains("<script>alert(1)</script>"), "{out}");
    }

    #[test]
    fn test_the_projects_table_has_seven_columns_the_last_sr_only() {
        let out = active_page(&[ONLINE], None, &[]);
        assert!(out.contains(r#"<h2 id="projects-h""#), "{out}");
        assert!(out.contains(r#"<caption class="sr-only">Projects</caption>"#), "{out}");
        assert!(out.contains("data-table-middle"), "{out}");
        let projects = &out[..out.find("Recent activity").unwrap()];
        let heads: Vec<&str> = projects
            .split(r#"scope="col">"#)
            .skip(1)
            .map(|rest| &rest[..rest.find("</th>").unwrap()])
            .collect();
        assert_eq!(
            heads,
            [
                "Project",
                "Server",
                "State",
                "Last updated",
                "Size",
                "Left out",
                r#"<span class="sr-only">Actions</span>"#
            ]
        );
        assert!(out.contains(r#"scope="row"><span class="font-mono">0803</span></th>"#), "{out}");
        assert!(
            out.contains(concat!(
                r#"<time datetime="2026-12-15T06:05:00Z" title="2026-12-15 06:05 UTC">4 hours ago"#,
                r#"<span class="sr-only"> (2026-12-15 06:05 UTC)</span></time>"#
            )),
            "{out}"
        );
        assert!(out.contains("2.24 GiB"), "{out}");
    }

    #[test]
    fn test_a_failed_or_refused_last_refresh_is_one_danger_line_under_the_state() {
        let failed = ProjectRow {
            last_refresh: Some(LastRefresh::Failed("unreachable")),
            ..ONLINE
        };
        let refused = ProjectRow {
            shortcode: "0868",
            state: State::Offline,
            last_refresh: Some(LastRefresh::Refused("public-guard")),
            last_updated: None,
            size: Size::None,
            ..ONLINE
        };
        let out = active_page(&[failed, refused], None, &[]);
        assert!(
            out.contains(r#"<span class="text-sm text-danger-700">Last refresh failed: unreachable</span>"#),
            "{out}"
        );
        assert!(out.contains("Last refresh refused: public guard"), "{out}");
        assert!(out.contains(r#"<span class="text-neutral-600">Never</span>"#), "{out}");
        assert!(out.contains(r#"<span class="text-neutral-600">None</span>"#), "{out}");
    }

    #[test]
    fn test_each_state_is_a_word_beside_a_decorative_dot() {
        for (state, word) in [
            (State::Online, "Online"),
            (State::Offline, "Offline"),
            (State::Empty, "Empty"),
            (State::Refreshing, "Refreshing"),
            (State::Unreadable, "Unreadable"),
        ] {
            let out = active_page(&[ProjectRow { state, ..ONLINE }], None, &[]);
            assert!(
                out.contains(&format!(r#"aria-hidden="true"></span>{word}</span>"#)),
                "{word}: {out}"
            );
        }
    }

    #[test]
    fn test_an_empty_project_says_so_in_plain_words_without_an_error_colour() {
        let empty = ProjectRow {
            state: State::Empty,
            last_updated: None,
            size: Size::None,
            left_out: LeftOut::Counted { resources: 3, values: 0 },
            ..ONLINE
        };
        let out = active_page(&[empty, ProjectRow { shortcode: "081C", ..ONLINE }], None, &[]);
        let shown = row_of(&out, "0803");
        assert!(
            shown.contains(r#"<span class="text-sm text-neutral-600">Nothing in the project is public</span>"#),
            "{shown}"
        );
        assert!(
            shown.contains(">3 resources</td>") && shown.contains(">Nothing online</span>"),
            "{shown}"
        );
        assert!(!shown.contains("danger") && !shown.contains("Never"), "{shown}");
        assert!(!row_of(&out, "081C").contains("Nothing in the project"), "{out}");
    }

    #[test]
    fn test_size_not_measured_is_muted() {
        let out = active_page(&[ProjectRow { size: Size::NotMeasured, ..ONLINE }], None, &[]);
        assert!(out.contains(r#"<span class="text-neutral-600">Not measured</span>"#), "{out}");
    }

    #[test]
    fn test_the_running_line_names_the_nightly_run_and_its_project() {
        let at = Running::Nightly { since: "06:00", project: Some("0803") };
        let out = active_page(&[ONLINE], Some(at), &[]);
        assert!(
            out.contains("Nightly run since 06:00 UTC, now at 0803. Refresh is available again when it ends."),
            "{out}"
        );
        assert!(out.contains("alert alert-info"), "{out}");
        let between = Running::Nightly { since: "06:00", project: None };
        let out = active_page(&[ONLINE], Some(between), &[]);
        assert!(out.contains("Nightly run since 06:00 UTC. Refresh is available"), "{out}");
        let idle = active_page(&[ONLINE], None, &[]);
        assert!(!idle.contains("alert-info"), "{idle}");
    }

    #[test]
    fn test_the_running_line_names_the_refresh_at_start_and_its_project() {
        for (project, line) in [
            (
                Some("0803"),
                "Refresh after the bridge's start, running since 10:40 UTC, now at 0803.",
            ),
            (None, "Refresh after the bridge's start, running since 10:40 UTC."),
        ] {
            let out = active_page(&[ONLINE], Some(Running::Start { since: "10:40", project }), &[]);
            assert!(
                out.contains(&format!("{line} Refresh is available again when it ends.")),
                "{out}"
            );
        }
    }

    #[test]
    fn test_idle_each_row_has_a_compact_secondary_refresh_button_posting_to_its_route() {
        let other = ProjectRow { shortcode: "081C", ..ONLINE };
        let out = active_page(&[ONLINE, other], None, &[]);
        for shortcode in ["0803", "081C"] {
            assert!(
                row_of(&out, shortcode).contains(&format!(
                    concat!(
                        r#"<form method="post" action="/vre-bridge/projects/{sc}/refresh">"#,
                        r#"<button class="btn btn-secondary btn-compact" type="submit" aria-label="Refresh {sc}">"#,
                        "Refresh</button></form>"
                    ),
                    sc = shortcode
                )),
                "{shortcode}: {out}"
            );
        }
    }

    #[test]
    fn test_while_anything_runs_no_row_has_a_refresh_button() {
        for running in [
            Running::Nightly { since: "06:00", project: None },
            Running::Start { since: "10:40", project: None },
            Running::Page { since: "10:42", project: "0803", name: "Lea Meier" },
        ] {
            let out = active_page(&[ONLINE], Some(running), &[]);
            assert!(!out.contains("/refresh\""), "{running:?}: {out}");
            assert!(!out.contains(">Refresh</button>"), "{running:?}: {out}");
        }
    }

    #[test]
    fn test_the_running_line_names_the_page_refresh_its_start_and_its_member() {
        let at = Running::Page { since: "10:42", project: "0803", name: "Lea Meier" };
        let out = active_page(&[ONLINE], Some(at), &[]);
        assert!(
            out.contains("Refreshing 0803 since 10:42 UTC (Lea Meier). Refresh is available again when it ends."),
            "{out}"
        );
        let named = Running::Page { since: "10:42", project: "0803", name: "<b>Lea</b>" };
        let out = active_page(&[ONLINE], Some(named), &[]);
        assert!(!out.contains("<b>Lea</b>"), "the name is escaped: {out}");
    }

    #[test]
    fn test_a_skipped_refresh_at_start_is_one_warning_naming_the_projects() {
        for (projects, named, them) in [
            (&["0803"][..], "0803", "Refresh the project below"),
            (&["0803", "0868"][..], "0803, 0868", "Refresh these projects below"),
        ] {
            let skipped: Vec<String> = projects.iter().map(|&project| project.to_owned()).collect();
            let status = Status::Active {
                next_run: Some(NEXT),
                storage: Storage::Unreadable,
                running: None,
                notice: None,
                skipped_at_start: &skipped,
                projects: &[ONLINE],
                pending_removal: &[],
                history: Ok(&[]),
                drift: None,
            };
            let out = page(&FRAME, status).into_string();
            assert_eq!(out.matches("alert-warning").count(), 1, "{out}");
            assert!(out.contains(&format!("published data of {named} may")), "{out}");
            assert!(out.contains(them), "{out}");
        }
    }

    fn with_notice(notice: Notice<'_>) -> String {
        let status = Status::Active {
            next_run: Some(NEXT),
            storage: Storage::Unreadable,
            running: None,
            notice: Some(notice),
            skipped_at_start: &[],
            projects: &[ONLINE],
            pending_removal: &[],
            history: Ok(&[]),
            drift: None,
        };
        page(&FRAME, status).into_string()
    }

    #[test]
    fn test_a_notice_is_one_info_line_above_the_projects() {
        for (notice, line) in [
            (
                Notice::LockHeld { project: Some("0868") },
                "Refresh of 0868 not started: a nightly run or another refresh is running.",
            ),
            (
                Notice::LockHeld { project: None },
                "Refresh not started: a nightly run or another refresh is running.",
            ),
            (
                Notice::NotAllowlisted { project: Some("0868") },
                "Refresh of 0868 not started: it is not on the allowlist.",
            ),
            (
                Notice::NotAllowlisted { project: None },
                "Refresh not started: it is not on the allowlist.",
            ),
            (
                Notice::NoSpace { project: Some("0868") },
                "Refresh of 0868 not started: there is not enough free space for a new copy of the project. \
                 Replaced copies are deleted about an hour after a refresh; try again later.",
            ),
            (
                Notice::Failed { project: None },
                "Refresh could not start. Try again in a minute; if it fails again, the operator finds the cause \
                 in the log.",
            ),
        ] {
            let out = with_notice(notice);
            let at = out.find(line).unwrap_or_else(|| panic!("{line}: {out}"));
            assert!(at < out.find("projects-h").unwrap(), "above the projects: {out}");
            assert_eq!(out.matches("alert alert-info").count(), 1, "{out}");
        }
    }

    /// The text between `<tr>` and `</tr>` of the row whose header cell holds `shortcode`.
    fn row_of<'a>(out: &'a str, shortcode: &str) -> &'a str {
        let marker = format!(r#"<span class="font-mono">{shortcode}</span>"#);
        let at = out.find(&marker).unwrap();
        let start = out[..at].rfind("<tr>").unwrap();
        let end = at + out[at..].find("</tr>").unwrap();
        &out[start..end]
    }

    #[test]
    fn test_each_project_pending_removal_is_one_muted_line() {
        let out = active_page(&[ONLINE], None, &["0854".to_owned()]);
        assert!(
            out.contains(
                r#"<p class="text-sm text-neutral-600">0854 is no longer allowlisted; its data is being removed.</p>"#
            ),
            "{out}"
        );
    }

    #[test]
    fn test_relative_across_the_minute_hour_and_day_boundaries() {
        for (secs, shown) in [
            (0, "just now"),
            (59, "just now"),
            (60, "1 minute ago"),
            (119, "1 minute ago"),
            (3_599, "59 minutes ago"),
            (3_600, "1 hour ago"),
            (4 * 3_600, "4 hours ago"),
            (86_399, "23 hours ago"),
            (86_400, "1 day ago"),
            (3 * 86_400 + 5, "3 days ago"),
        ] {
            assert_eq!(relative(secs), shown, "{secs}");
        }
    }

    #[test]
    fn test_binary_bytes_across_kib_mib_and_gib() {
        for (bytes, shown) in [
            (0, "0 B"),
            (1_023, "1023 B"),
            (1_024, "1.00 KiB"),
            (10 * 1_024, "10.0 KiB"),
            (1_047_552, "1023 KiB"),
            (1_048_575, "1.00 MiB"),
            (102_351, "100 KiB"),
            (10_235, "10.0 KiB"),
            (1_048_576, "1.00 MiB"),
            (264_241_152, "252 MiB"),
            (2_405_181_686, "2.24 GiB"),
            (10 * 1_073_741_824, "10.0 GiB"),
        ] {
            assert_eq!(binary_bytes(bytes), shown, "{bytes}");
        }
    }
}
