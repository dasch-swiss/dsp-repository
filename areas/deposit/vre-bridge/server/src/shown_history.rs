//! History rows as the pages show them: each row's event read into `vre-bridge-web`'s
//! vocabulary, and the account ids of the members who started them turned into names through
//! the `Directory` port.

use std::collections::BTreeMap;
use std::time::Duration;

use tracing::error;
use vre_bridge_ports::Directory;
use vre_bridge_store::history::{Event, Kind, OverrideDetail, Trigger};
use vre_bridge_web::history::{By, Change, Entry, What};

/// One row, owned, for the view's borrowed [`Entry`].
pub(crate) struct ShownEntry {
    when: String,
    datetime: String,
    event: Event,
    by: ShownBy,
}

enum ShownBy {
    Member(String),
    RemovedAccount,
    NameUnavailable,
    NightlyRun,
    BridgeStart,
    Operator,
    Nobody,
}

impl ShownEntry {
    /// The row as the view takes it; `None` for one this build has no words for.
    fn entry(&self) -> Option<Entry<'_>> {
        Some(Entry {
            when: &self.when,
            datetime: &self.datetime,
            project: self.event.project.as_deref(),
            what: what(&self.event)?,
            by: match &self.by {
                ShownBy::Member(name) => By::Member(name),
                ShownBy::RemovedAccount => By::RemovedAccount,
                ShownBy::NameUnavailable => By::NameUnavailable,
                ShownBy::NightlyRun => By::NightlyRun,
                ShownBy::BridgeStart => By::BridgeStart,
                ShownBy::Operator => By::Operator,
                ShownBy::Nobody => By::Nobody,
            },
        })
    }
}

/// The views of `shown`, leaving out (and logging) a row with no words.
pub(crate) fn entries(shown: &[ShownEntry]) -> Vec<Entry<'_>> {
    shown
        .iter()
        .filter_map(|row| {
            let entry = row.entry();
            if entry.is_none() {
                error!(
                    kind = row.event.kind.as_str(),
                    outcome = row.event.outcome.as_deref(),
                    "a history row has no phrase; it is not shown"
                );
            }
            entry
        })
        .collect()
}

/// How long a page waits for the directory before it shows "Name unavailable".
const NAMES_WITHIN: Duration = Duration::from_secs(2);

/// `events` with each member's name, asked of `directory` once for all of them. An id the
/// directory omits is a removed account; a directory that fails names no one, and the rows
/// still show.
pub(crate) async fn shown(directory: &dyn Directory, events: Vec<Event>) -> Vec<ShownEntry> {
    let mut ids: Vec<String> = events
        .iter()
        .filter(|event| event.trigger == Some(Trigger::Page))
        .filter_map(|event| event.account_id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    let names: Option<BTreeMap<String, String>> = if ids.is_empty() {
        Some(BTreeMap::new())
    } else {
        match tokio::time::timeout(NAMES_WITHIN, directory.display_names(&ids)).await {
            Ok(Ok(names)) => Some(names.into_iter().collect()),
            Ok(Err(e)) => {
                error!(error = %e, "the history's names cannot be read from the directory");
                None
            }
            Err(_) => {
                error!(within = ?NAMES_WITHIN, "the directory did not answer for the history's names");
                None
            }
        }
    };
    events
        .into_iter()
        .map(|event| {
            let by = match (event.trigger, &event.account_id) {
                (Some(Trigger::Nightly), _) => ShownBy::NightlyRun,
                (Some(Trigger::Start), _) => ShownBy::BridgeStart,
                (Some(Trigger::Operator), _) => ShownBy::Operator,
                (Some(Trigger::Page), Some(id)) => match &names {
                    None => ShownBy::NameUnavailable,
                    Some(names) => names.get(id).map_or(ShownBy::RemovedAccount, |n| ShownBy::Member(n.clone())),
                },
                (Some(Trigger::Page) | None, _) => ShownBy::Nobody,
            };
            ShownEntry {
                when: event.at.format("%Y-%m-%d %H:%M").to_string(),
                datetime: event.at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                event,
                by,
            }
        })
        .collect()
}

/// What `event` is in the pages' words; `None` for an outcome this build does not know.
fn what(event: &Event) -> Option<What<'_>> {
    let reason = event.reason.as_deref();
    let restart = reason == Some("restart");
    let ended = event.ended_at.is_some();
    Some(match (event.kind, ended, event.outcome.as_deref()) {
        (Kind::Refresh, false, _) => What::RefreshRunning,
        (Kind::Refresh, true, Some("refreshed")) => What::Refreshed,
        (Kind::Refresh, true, Some("unchanged")) => What::Unchanged,
        (Kind::Refresh, true, Some("empty")) => What::Empty,
        (Kind::Refresh, true, Some("failed")) => What::RefreshFailed(reason),
        (Kind::Refresh, true, Some("refused")) => What::RefreshRefused(reason),
        (Kind::Refresh, true, Some("interrupted")) => What::RefreshInterrupted { restart },
        (Kind::RefreshRefused, ..) => What::RefreshNotStarted(reason),
        (Kind::Withdrawn, ..) => What::Withdrawn,
        (Kind::RemovalFailed, ..) => What::RemovalFailed(reason),
        (Kind::NightlyRun, false, _) => What::NightlyRunRunning,
        (Kind::NightlyRun, true, None) => {
            What::NightlyRun { minutes: (event.duration_ms.unwrap_or(0) + 30_000) / 60_000 }
        }
        (Kind::NightlyRun, true, Some("interrupted")) => What::NightlyRunInterrupted { restart },
        (Kind::Override, ..) => What::Override(change(event.detail.as_deref())),
        (Kind::Refresh | Kind::NightlyRun, true, _) => return None,
    })
}

fn change(detail: Option<&str>) -> Change<'_> {
    match detail.and_then(OverrideDetail::parse) {
        Some(OverrideDetail::Add { server, .. }) => Change::Added { server },
        Some(OverrideDetail::Remove { .. }) => Change::Removed,
        Some(OverrideDetail::Server { from, to, .. }) => Change::Moved { from, to },
        None => Change::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};
    use vre_bridge_ports::FakeDirectory;
    use vre_bridge_store::history::OUTCOMES;

    use super::*;

    fn at() -> DateTime<Utc> {
        "2026-12-15T09:58:12Z".parse().unwrap()
    }

    fn event(kind: Kind, ended: bool, outcome: Option<&str>, reason: Option<&str>) -> Event {
        Event {
            ended_at: ended.then(at),
            outcome: outcome.map(str::to_owned),
            reason: reason.map(str::to_owned),
            duration_ms: Some(9 * 60_000 + 29_999),
            detail: (kind == Kind::Override)
                .then(|| OverrideDetail::Server { shortcode: "0803", from: "stage", to: "rdu-31" }.to_detail()),
            ..Event::new(kind, at())
        }
    }

    /// Every kind and every outcome the schema admits, each with its phrase and colour. The
    /// schema's `CHECK` lists are pinned to `Kind::ALL` and `OUTCOMES` in the store.
    #[test]
    fn test_every_kind_and_outcome_the_schema_admits_has_its_phrase_and_colour() {
        let cases = [
            (Kind::Refresh, false, None, None, "Refresh running", false),
            (Kind::Refresh, true, Some("refreshed"), None, "Refreshed", false),
            (Kind::Refresh, true, Some("unchanged"), None, "Unchanged", false),
            (
                Kind::Refresh,
                true,
                Some("empty"),
                None,
                "Empty: nothing in the project is public",
                false,
            ),
            (
                Kind::Refresh,
                true,
                Some("failed"),
                Some("unreachable"),
                "Refresh failed: unreachable",
                true,
            ),
            (
                Kind::Refresh,
                true,
                Some("refused"),
                Some("public-guard"),
                "Refresh refused: public guard",
                true,
            ),
            (
                Kind::Refresh,
                true,
                Some("interrupted"),
                Some("restart"),
                "Refresh interrupted by a restart",
                true,
            ),
            (
                Kind::RefreshRefused,
                true,
                Some("refused"),
                Some("lock_held"),
                "Refresh not started: lock held",
                true,
            ),
            (Kind::Withdrawn, true, None, None, "Removed from the Access Area", false),
            (
                Kind::RemovalFailed,
                true,
                Some("failed"),
                Some("store"),
                "Removal failed: store",
                true,
            ),
            (Kind::NightlyRun, false, None, None, "Nightly run running", false),
            (Kind::NightlyRun, true, None, None, "Nightly run, 9 min", false),
            (
                Kind::NightlyRun,
                true,
                Some("interrupted"),
                Some("restart"),
                "Nightly run interrupted by a restart",
                true,
            ),
            (Kind::Override, true, None, None, "Override: stage › rdu-31", false),
        ];
        for (kind, ended, outcome, reason, phrase, danger) in cases {
            let row = event(kind, ended, outcome, reason);
            let read = what(&row).unwrap_or_else(|| panic!("{kind:?} {outcome:?} has no phrase"));
            assert_eq!(read.phrase(), phrase, "{kind:?} {outcome:?}");
            assert_eq!(read.is_danger(), danger, "{kind:?} {outcome:?}");
        }
        for kind in Kind::ALL {
            assert!(cases.iter().any(|case| case.0 == kind), "{kind:?} has no case");
        }
        for outcome in OUTCOMES {
            assert!(
                what(&event(Kind::Refresh, true, Some(outcome), Some("x"))).is_some(),
                "a refresh that ended {outcome} has no phrase"
            );
        }
    }

    /// The words a refresh's report writes are the words the schema and the pages know. A new
    /// `Outcome` variant fails to compile in the match until it is listed here.
    #[test]
    fn test_every_refresh_outcome_word_is_one_the_schema_admits() {
        use vre_bridge_core::{FailureReason, Outcome, RefusalReason};

        let refused = RefusalReason::ALL.map(Outcome::Refused);
        let failed = FailureReason::ALL.map(Outcome::Failed);
        let all = [Outcome::Unchanged, Outcome::Refreshed, Outcome::Empty, Outcome::Removed]
            .into_iter()
            .chain(refused)
            .chain(failed);
        for outcome in all {
            let from_a_refresh = match outcome {
                Outcome::Unchanged | Outcome::Refreshed | Outcome::Empty | Outcome::Refused(_) | Outcome::Failed(_) => {
                    true
                }
                // A removal is a `withdrawn` row, not a refresh's outcome.
                Outcome::Removed => false,
            };
            if !from_a_refresh {
                continue;
            }
            assert!(OUTCOMES.contains(&outcome.as_str()), "{outcome:?}");
        }
    }

    #[test]
    fn test_an_overrides_detail_reads_as_its_change() {
        for (detail, change_read) in [
            (Some("add 0854=rdu-31"), Change::Added { server: "rdu-31" }),
            (Some("remove 0854"), Change::Removed),
            (Some("server 0803=stage>rdu-31"), Change::Moved { from: "stage", to: "rdu-31" }),
            (Some("server 0803=stage"), Change::Unknown),
            (Some("rename 0803"), Change::Unknown),
            (None, Change::Unknown),
        ] {
            assert_eq!(change(detail), change_read, "{detail:?}");
        }
    }

    fn by(trigger: Option<Trigger>, account_id: Option<&str>) -> Event {
        Event {
            trigger,
            account_id: account_id.map(str::to_owned),
            ..event(Kind::Refresh, true, Some("refreshed"), None)
        }
    }

    fn shown_by(rows: &[ShownEntry]) -> Vec<By<'_>> {
        rows.iter().map(|row| row.entry().unwrap().by).collect()
    }

    #[tokio::test]
    async fn test_by_is_the_members_name_a_removed_account_the_nightly_run_the_start_or_the_operator() {
        let directory = FakeDirectory::new().with_account("account-lea", "Lea Meier");
        let rows = shown(
            &directory,
            vec![
                by(Some(Trigger::Page), Some("account-lea")),
                by(Some(Trigger::Page), Some("account-gone")),
                by(Some(Trigger::Nightly), None),
                by(Some(Trigger::Start), None),
                by(Some(Trigger::Operator), None),
                by(None, None),
            ],
        )
        .await;
        assert_eq!(
            shown_by(&rows),
            [
                By::Member("Lea Meier"),
                By::RemovedAccount,
                By::NightlyRun,
                By::BridgeStart,
                By::Operator,
                By::Nobody
            ]
        );
        assert_eq!(rows[0].entry().unwrap().when, "2026-12-15 09:58");
        assert_eq!(rows[0].entry().unwrap().datetime, "2026-12-15T09:58:12Z");
    }

    #[tokio::test]
    async fn test_a_failing_directory_shows_name_unavailable_and_the_other_rows() {
        let directory = FakeDirectory::failing();
        let rows = shown(
            &directory,
            vec![
                by(Some(Trigger::Page), Some("account-lea")),
                by(Some(Trigger::Nightly), None),
            ],
        )
        .await;
        assert_eq!(shown_by(&rows), [By::NameUnavailable, By::NightlyRun]);
    }
}
