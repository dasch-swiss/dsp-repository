//! The status page, `GET /vre-bridge`: the summary row of an active bridge, or the inactive page
//! with its reason.

use maud::{html, Markup};

use crate::{render, Frame, NAV};

/// What the status page shows.
#[derive(Debug, Clone, Copy)]
pub enum Status<'a> {
    Active {
        /// `None` only past the clock's range, when no next run can be computed.
        next_run: Option<NextRun<'a>>,
    },
    /// The reason as the page may show it: the variable and a fixed cause, no path or error.
    Inactive { reason: &'a str },
}

/// The next nightly run, written by the caller.
#[derive(Debug, Clone, Copy)]
pub struct NextRun<'a> {
    /// `2026-12-16 06:00`, in UTC: the information.
    pub utc: &'a str,
    /// `07:00 Europe/Zurich`: a convenience, shown on hover.
    pub local: &'a str,
}

const H1: &str = "font-display font-semibold text-2xl text-neutral-900";

/// The status page; titled "Status" whether the bridge is active or not.
#[must_use]
pub fn page(frame: &Frame<'_>, status: Status<'_>) -> Markup {
    let content = match status {
        Status::Active { next_run } => active(next_run),
        Status::Inactive { reason } => inactive(reason),
    };
    render(frame, "Status", NAV, content)
}

fn active(next_run: Option<NextRun<'_>>) -> Markup {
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
                        span title=(next.local) { "Next run " (next.utc) " UTC" }
                    }
                }
            }
        }
    }
}

fn inactive(reason: &str) -> Markup {
    html! {
        div class="flex flex-col gap-3 max-w-2xl py-12" {
            h1 class=(H1) { "The bridge is inactive" }
            p class="font-mono text-sm text-neutral-700 break-words" { (reason) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FRAME;

    const NEXT: NextRun<'static> = NextRun { utc: "2026-12-16 06:00", local: "07:00 Europe/Zurich" };

    #[test]
    fn test_active_page_has_one_h1_the_state_and_the_next_run() {
        let out = page(&FRAME, Status::Active { next_run: Some(NEXT) }).into_string();
        assert!(out.contains("<title>Status — DaSCH VRE Bridge</title>"), "{out}");
        assert_eq!(out.matches("<h1").count(), 1, "{out}");
        assert!(out.contains(">Status</h1>"), "{out}");
        assert!(out.contains("Active"), "{out}");
        assert!(
            out.contains(r#"<span title="07:00 Europe/Zurich">Next run 2026-12-16 06:00 UTC</span>"#),
            "{out}"
        );
        assert!(out.contains(r#"aria-current="page">Status</a>"#), "{out}");
    }

    #[test]
    fn test_active_page_without_a_next_run_omits_it() {
        let out = page(&FRAME, Status::Active { next_run: None }).into_string();
        assert!(!out.contains("Next run"), "{out}");
    }

    #[test]
    fn test_inactive_page_shows_the_reason_and_no_summary_row() {
        let reason = "EDITOR_VRE_BRIDGE_TIME_ZONE is not an IANA time zone name";
        let out = page(&FRAME, Status::Inactive { reason }).into_string();
        assert!(out.contains("<title>Status — DaSCH VRE Bridge</title>"), "{out}");
        assert_eq!(out.matches("<h1").count(), 1, "{out}");
        assert!(out.contains(">The bridge is inactive</h1>"), "{out}");
        assert!(out.contains(reason), "{out}");
        assert!(!out.contains("Active"), "{out}");
        assert!(!out.contains("Next run"), "{out}");
        assert!(!out.contains("<table"), "{out}");
    }

    #[test]
    fn test_the_reason_is_escaped() {
        let out = page(&FRAME, Status::Inactive { reason: "<script>alert(1)</script>" }).into_string();
        assert!(!out.contains("<script>alert(1)</script>"), "{out}");
    }
}
