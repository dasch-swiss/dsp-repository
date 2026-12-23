//! What the bridge writes to its history (`vre_bridge_store::history`): each report, through
//! [`HistoryReport`] beside `OtelReport`, each nightly run's own row, through [`NightlyRow`], and
//! a page refresh's opened or refused row.
//! No row carries an address; an account id only for an event a member started.

use std::path::Path;
use std::sync::Arc;

use jiff::SignedDuration;
use tokio::time::Instant;
use tracing::{error, info, warn};
use vre_bridge_core::{AllowlistEntry, Delta, Outcome, ServerId};
use vre_bridge_ports::Principal;
use vre_bridge_store::history::{
    End, Event, EventKey, EventSizes, History, HistoryError, Kind, LeftOut, OverrideDetail, Trigger,
};
use vre_bridge_store::Online;

use crate::bridge::Active;
use crate::nightly::NO_PROJECT;
use crate::withhold::withheld;
use crate::{LeftOutCount, LeftOutOf, RefreshReport, RefreshSizes, Report};

/// Whether the bridge keeps a history, and its handle when it does.
#[derive(Debug, Clone)]
pub(crate) enum HistoryState {
    Kept(History),
    /// The file could not be opened; the cause is logged.
    Unavailable,
    /// No file is configured (`EDITOR_DB_DIR` unset).
    NotKept,
}

impl HistoryState {
    /// The history at `path`, its writer thread's panics withheld as the bridge's own.
    pub(crate) fn open(path: Option<&Path>) -> Self {
        let Some(path) = path else {
            return Self::NotKept;
        };
        match History::open(path, withheld) {
            Ok(history) => Self::Kept(history),
            Err(e) => {
                error!(path = %path.display(), error = %e, "the VRE bridge's history is unavailable");
                Self::Unavailable
            }
        }
    }

    pub(crate) fn history(&self) -> Option<&History> {
        match self {
            Self::Kept(history) => Some(history),
            Self::Unavailable | Self::NotKept => None,
        }
    }
}

fn sizes(sizes: Option<RefreshSizes>) -> Option<EventSizes> {
    sizes.map(|s| EventSizes {
        dump: s.dump,
        unpacked: s.unpacked,
        snapshot: s.snapshot,
        media: s.media,
    })
}

fn millis(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// Writes one row per report: a withdrawal (`withdrawn`), a failed removal (`removal_failed`),
/// and a refresh, which closes the row it opened when it carries an [`EventKey`] and is written
/// finished otherwise.
pub(crate) struct HistoryReport(pub(crate) History);

impl Report for HistoryReport {
    fn refresh(&self, r: &RefreshReport) {
        if let Some(LeftOutCount { of: LeftOutOf::Generation(generation), left_out }) = &r.left_out {
            self.0.set_left_out(LeftOut {
                project: r.project.clone(),
                generation: generation.as_str().to_owned(),
                resources: left_out.resources as u64,
                values: left_out.values as u64,
            });
        }
        if matches!(r.outcome, Outcome::Removed | Outcome::Empty) {
            self.0.forget_left_out(&r.project);
        }
        let outcome = (r.outcome != Outcome::Removed).then(|| r.outcome.as_str().to_owned());
        let reason = r.outcome.reason().map(str::to_owned);
        let kind = match (r.outcome, &r.server) {
            (Outcome::Removed, _) => Kind::Withdrawn,
            // A removal names no server: its allowlist entry is gone.
            (_, None) => Kind::RemovalFailed,
            (_, Some(_)) => Kind::Refresh,
        };
        if let (Kind::Refresh, Some(key)) = (kind, &r.event_key) {
            self.0.end(
                key,
                End {
                    ended_at: r.ended_at,
                    outcome,
                    reason,
                    duration_ms: Some(millis(r.duration)),
                    sizes: sizes(r.sizes),
                },
            );
            return;
        }
        let at = SignedDuration::try_from(r.duration)
            .ok()
            .and_then(|took| r.ended_at.checked_sub(took).ok())
            .unwrap_or(r.ended_at);
        self.0.append(Event {
            ended_at: Some(r.ended_at),
            trigger: Some(if kind == Kind::Refresh {
                r.trigger
            } else {
                Trigger::Nightly
            }),
            project: (r.project != NO_PROJECT).then(|| r.project.clone()),
            server: r.server.as_ref().map(|server| server.as_str().to_owned()),
            outcome,
            reason,
            duration_ms: (kind == Kind::Refresh).then(|| millis(r.duration)),
            sizes: sizes(r.sizes),
            ..Event::new(kind, at)
        });
    }
}

/// Hands every report to each of its reports, in order.
pub(crate) struct Reports(pub(crate) Vec<Arc<dyn Report>>);

impl Report for Reports {
    fn refresh(&self, report: &RefreshReport) {
        for inner in &self.0 {
            inner.refresh(report);
        }
    }

    fn online(&self, project: &str, online: Option<Online>) {
        for inner in &self.0 {
            inner.online(project, online);
        }
    }
}

/// A nightly run's open row, closed when this drops: with its duration after
/// [`finish`](Self::finish), as `interrupted` on any other return or a panic.
pub(crate) struct NightlyRow<'a> {
    active: &'a Active,
    key: EventKey,
    started: Instant,
    finished: bool,
}

impl NightlyRow<'_> {
    pub(crate) fn finish(mut self) {
        self.finished = true;
    }
}

impl Drop for NightlyRow<'_> {
    fn drop(&mut self) {
        let Some(history) = &self.active.history else {
            return;
        };
        history.end(
            &self.key,
            End {
                ended_at: self.active.clock.now(),
                outcome: (!self.finished).then(|| "interrupted".to_owned()),
                reason: None,
                duration_ms: Some(millis(self.started.elapsed())),
                sizes: None,
            },
        );
    }
}

impl Active {
    /// Opens the nightly run's row and prunes the history, at the run's start.
    pub(crate) fn nightly_row(&self) -> NightlyRow<'_> {
        let key = EventKey::new();
        if let Some(history) = &self.history {
            let now = self.clock.now();
            history.prune(now);
            history.append(Event {
                event_key: Some(key.clone()),
                trigger: Some(Trigger::Nightly),
                ..Event::new(Kind::NightlyRun, now)
            });
        }
        NightlyRow { active: self, key, started: Instant::now(), finished: false }
    }

    /// Opens the page refresh's `refresh` row; `None` without a history.
    pub(crate) fn page_row(&self, entry: &AllowlistEntry, member: &Principal) -> Option<EventKey> {
        let history = self.history.as_ref()?;
        let key = EventKey::new();
        history.append(Event {
            event_key: Some(key.clone()),
            trigger: Some(Trigger::Page),
            project: Some(entry.shortcode.clone()),
            server: Some(entry.server.as_str().to_owned()),
            account_id: Some(member.account_id.clone()),
            ..Event::new(Kind::Refresh, self.clock.now())
        });
        Some(key)
    }

    /// A refused page refresh's `refresh_refused` row, with the refusal's `reason`.
    pub(crate) fn refused_row(
        &self,
        shortcode: &str,
        entry: Option<&AllowlistEntry>,
        reason: &str,
        member: &Principal,
    ) {
        let Some(history) = &self.history else {
            return;
        };
        let now = self.clock.now();
        history.append(Event {
            ended_at: Some(now),
            trigger: Some(Trigger::Page),
            project: Some(shortcode.to_owned()),
            server: entry.map(|entry| entry.server.as_str().to_owned()),
            outcome: Some("refused".to_owned()),
            reason: Some(reason.to_owned()),
            account_id: Some(member.account_id.clone()),
            ..Event::new(Kind::RefreshRefused, now)
        });
    }

    /// Logs an applied override with the member's account id and writes its `override` row;
    /// `from` is the server a moved project had.
    pub(crate) fn record_override(&self, delta: &Delta, from: Option<&ServerId>, member: &Principal) {
        let shortcode = delta.shortcode();
        let (action, detail, after) = match (delta, from) {
            (Delta::Add { server, .. }, _) => ("add", OverrideDetail::Add { shortcode, server }, Some(server.as_str())),
            (Delta::Server { server, .. }, Some(from)) => (
                "server",
                OverrideDetail::Server { shortcode, from: from.as_str(), to: server },
                Some(server.as_str()),
            ),
            (Delta::Remove { .. }, _) => ("remove", OverrideDetail::Remove { shortcode }, None),
            (Delta::Server { .. }, None) => {
                error!(project = %shortcode, "a moved project had no server; the override is not recorded");
                return;
            }
        };
        info!(
            vre_bridge.override.action = action,
            project = %shortcode,
            server = after.unwrap_or("(none)"),
            auth.subject = %member.account_id,
            "an override changed the effective allowlist"
        );
        let Some(history) = &self.history else {
            return;
        };
        let now = self.clock.now();
        history.append(Event {
            ended_at: Some(now),
            trigger: Some(Trigger::Page),
            project: Some(shortcode.to_owned()),
            server: after.map(str::to_owned),
            account_id: Some(member.account_id.clone()),
            detail: Some(detail.to_detail()),
            ..Event::new(Kind::Override, now)
        });
    }

    /// Before the start-time work: prunes the history, as a nightly run does, so a bridge that runs
    /// none keeps no row past the retention either; closes the rows a previous process left open;
    /// and takes each allowlisted project's last check and last outcome from the history into the
    /// ledger.
    pub(crate) async fn start_history(&self) {
        let Some(history) = self.history.clone() else {
            return;
        };
        history.prune(self.clock.now());
        history.close_interrupted(self.built_at);
        let read = crate::withhold::spawn_blocking(move || {
            // The writer thread closes the open rows; read only once it has, or an interrupted
            // refresh would leave the outcome before it seeded.
            if !history.flush(crate::bridge::FLUSH_BOUND) {
                warn!("the history's start-time writes did not finish in time; the outcomes read may predate them");
            }
            Ok::<_, HistoryError>((history.last_checks()?, history.last_outcomes()?))
        })
        .await;
        let (last_checks, last_outcomes) = match read {
            Ok(Ok(read)) => read,
            Ok(Err(e)) => {
                error!(error = %e, "the last checks and outcomes cannot be read from the history");
                return;
            }
            Err(join) => {
                error!(
                    panicked = join.is_panic(),
                    "reading the last checks and outcomes did not finish"
                );
                return;
            }
        };
        let allowlisted = self.allowlist().shortcodes();
        for (project, at) in last_checks.iter().filter(|(p, _)| allowlisted.contains(p)) {
            self.ledger.seed_last_check(project, *at);
        }
        for last in last_outcomes.iter().filter(|last| allowlisted.contains(&last.project)) {
            // An interrupted refresh has no outcome of its own: the row shows none.
            let outcome = last.outcome.as_deref();
            if let Some(outcome) = outcome.and_then(|o| Outcome::parse(o, last.reason.as_deref())) {
                self.ledger.seed_last_outcome(&last.project, outcome);
            }
        }
    }
}
