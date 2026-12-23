//! What a refresh reports once it has ended: the outcome line and the metrics, meter scope
//! [`METER_SCOPE`]. Every attribute value comes from the allowlist, a shortcode directory of a
//! subtree or a fixed set, so the series stay few.

use std::time::Duration;

use chrono::{DateTime, Utc};
use opentelemetry::metrics::{Counter, Meter};
use opentelemetry::KeyValue;
use shared_stand_in::Generation;
use vre_bridge_core::{Outcome, ServerId};
use vre_bridge_lift::LeftOut;
use vre_bridge_store::history::{EventKey, Trigger};
use vre_bridge_store::Online;

use crate::ledger::{ProjectLedger, ProjectState, Status};

/// The meter scope of the bridge's instruments.
pub const METER_SCOPE: &str = "vre_bridge";

/// The `server` attribute of a removal, whose allowlist entry is gone: not a server id
/// (`[a-z0-9-]{1,32}`), so it names no configured server.
pub(crate) const NO_SERVER: &str = "(none)";

/// One ended refresh, or one removal. A busy dump slot is no outcome; only giving up on it is
/// reported, as a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshReport {
    pub project: String,
    /// The allowlist entry's server; `None` for [`Outcome::Removed`], whose entry is gone.
    pub server: Option<ServerId>,
    pub outcome: Outcome,
    pub duration: Duration,
    /// When the refresh or removal ended, by the [`Clock`](crate::Clock).
    pub ended_at: DateTime<Utc>,
    /// Set for [`Outcome::Refreshed`] only.
    pub sizes: Option<RefreshSizes>,
    pub left_out: Option<LeftOutCount>,
    /// What started the refresh; a removal's is [`Trigger::Nightly`].
    pub trigger: Trigger,
    /// The history row the refresh opened when it started, which its end closes; `None` for a
    /// refresh that opened none, whose row is written when it ends.
    pub event_key: Option<EventKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOutCount {
    pub of: LeftOutOf,
    pub left_out: LeftOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftOutOf {
    Generation(Generation),
    Everything { already: bool },
}

/// The bytes a successful refresh handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefreshSizes {
    /// The downloaded dump zip.
    pub dump: u64,
    /// The entries extracted from the zip, as written to the private work directory.
    pub unpacked: u64,
    /// The interim snapshot written to `sync`.
    pub snapshot: u64,
    /// Everything written to the `media` generation.
    pub media: u64,
}

/// Where a refresh's outcome goes.
pub trait Report: Send + Sync {
    fn refresh(&self, report: &RefreshReport);

    /// What an allowlisted project has online, as read after recovery: `None` without a valid
    /// pair of tokens.
    fn online(&self, _project: &str, _online: Option<Online>) {}
}

fn already_empty(r: &RefreshReport) -> bool {
    r.left_out
        .as_ref()
        .is_some_and(|count| count.of == LeftOutOf::Everything { already: true })
}

/// The outcome line alone: info for a success, warning for a refusal and for a project that became
/// empty, error for a failure.
#[derive(Debug, Clone, Copy, Default)]
pub struct LogReport;

impl Report for LogReport {
    fn refresh(&self, r: &RefreshReport) {
        // `tracing`'s level must be a constant, hence one call per level.
        macro_rules! outcome_line {
            ($level:ident, $message:literal) => {
                tracing::$level!(
                    project = %r.project,
                    server = r.server.as_ref().map(ServerId::as_str),
                    vre_bridge.trigger = r.trigger.as_str(),
                    outcome = r.outcome.as_str(),
                    reason = r.outcome.reason(),
                    duration_secs = r.duration.as_secs_f64(),
                    dump_bytes = r.sizes.map(|s| s.dump),
                    unpacked_bytes = r.sizes.map(|s| s.unpacked),
                    snapshot_bytes = r.sizes.map(|s| s.snapshot),
                    media_bytes = r.sizes.map(|s| s.media),
                    left_out_resources = r.left_out.as_ref().map(|l| l.left_out.resources),
                    left_out_values = r.left_out.as_ref().map(|l| l.left_out.values),
                    $message
                )
            };
        }
        match r.outcome {
            Outcome::Unchanged | Outcome::Refreshed => outcome_line!(info, "refresh ended"),
            Outcome::Empty if already_empty(r) => outcome_line!(info, "refresh ended"),
            Outcome::Empty | Outcome::Refused(_) => outcome_line!(warn, "refresh ended"),
            Outcome::Failed(_) => outcome_line!(error, "refresh ended"),
            Outcome::Removed => outcome_line!(warn, "project withdrawn: it is no longer allowlisted"),
        }
    }
}

/// The outcome line, as [`LogReport`] writes it, and the metrics: the counter
/// `vre_bridge.refresh.outcomes` by `project`, `server`, `outcome` and `trigger` (a removal counts
/// with `server` [`NO_SERVER`]). A refresh's duration and sizes are in its outcome line alone:
/// about one refresh per project a night is too few for a histogram's buckets to pay for their
/// series.
///
/// The observable gauges `vre_bridge.project.online`, `.last_check`, `.last_write` and
/// `.online_size` read the bridge's [`ProjectLedger`] alone, never the file system; the ledger is
/// written by [`Ledgered`](crate::ledger::Ledgered), not here.
pub(crate) struct OtelReport {
    outcomes: Counter<u64>,
}

/// One gauge point: its value and attributes.
type Point = (u64, Vec<KeyValue>);

/// Registers the gauge `name` on `meter`; its callback observes `points` of each project the
/// ledger knows.
fn project_gauge(
    meter: &Meter,
    ledger: &ProjectLedger,
    name: &'static str,
    description: &'static str,
    unit: Option<&'static str>,
    points: fn(&str, &ProjectState) -> Vec<Point>,
) {
    let ledger = ledger.clone();
    let builder = meter.u64_observable_gauge(name).with_description(description);
    let builder = match unit {
        Some(unit) => builder.with_unit(unit),
        None => builder,
    };
    builder
        .with_callback(move |observer| {
            ledger.each(|project, state| {
                for (value, attributes) in points(project, state) {
                    observer.observe(value, &attributes);
                }
            });
        })
        .build();
}

fn project_attr(project: &str) -> Vec<KeyValue> {
    vec![KeyValue::new("project", project.to_owned())]
}

impl OtelReport {
    /// The instruments on `meter`, the gauges over `ledger`. Made after the process's meter
    /// provider is installed, since instruments made before stay no-ops.
    pub(crate) fn new(meter: &Meter, ledger: &ProjectLedger) -> Self {
        project_gauge(
            meter,
            ledger,
            "vre_bridge.project.online",
            "1 when an allowlisted project has a current generation online, 0 when it has none",
            None,
            |project, state| match state.status {
                Status::Unknown => Vec::new(),
                Status::Offline => vec![(0, project_attr(project))],
                Status::Online { .. } => vec![(1, project_attr(project))],
            },
        );
        project_gauge(
            meter,
            ledger,
            "vre_bridge.project.last_check",
            "When the project was last checked (refreshed or unchanged), or its token written",
            Some("s"),
            |project, state| match (state.status, state.last_check) {
                (Status::Online { .. }, Some(at)) => vec![(at, project_attr(project))],
                _ => Vec::new(),
            },
        );
        project_gauge(
            meter,
            ledger,
            "vre_bridge.project.last_write",
            "When the project's current generation was written",
            Some("s"),
            |project, state| match state.status {
                Status::Online { last_write, .. } => vec![(last_write, project_attr(project))],
                _ => Vec::new(),
            },
        );
        project_gauge(
            meter,
            ledger,
            "vre_bridge.project.online_size",
            "The bytes of the project's current generation, by location",
            Some("By"),
            |project, state| match state.status {
                Status::Online { sizes: Some(sizes), .. } => [("sync", sizes.sync), ("media", sizes.media)]
                    .into_iter()
                    .map(|(location, bytes)| {
                        let mut attributes = project_attr(project);
                        attributes.push(KeyValue::new("location", location));
                        (bytes, attributes)
                    })
                    .collect(),
                _ => Vec::new(),
            },
        );
        Self {
            outcomes: meter
                .u64_counter("vre_bridge.refresh.outcomes")
                .with_description("Refreshes ended, and projects withdrawn, by outcome")
                .build(),
        }
    }
}

impl Report for OtelReport {
    fn refresh(&self, r: &RefreshReport) {
        LogReport.refresh(r);
        let server = r.server.as_ref().map_or(NO_SERVER, ServerId::as_str).to_owned();
        let attributes = [
            KeyValue::new("project", r.project.clone()),
            KeyValue::new("server", server),
            KeyValue::new("outcome", r.outcome.as_str()),
            KeyValue::new("trigger", r.trigger.as_str()),
        ];
        self.outcomes.add(1, &attributes);
    }
}

/// The observable gauge `vre_bridge.active` on `meter`: `1` for an active bridge, `0` for an
/// inactive one, so a deployment whose bridge does nothing shows. Its callback stays registered
/// with the meter provider when the handle is dropped.
pub(crate) fn observe_active(meter: &Meter, active: bool) {
    let value = u64::from(active);
    meter
        .u64_observable_gauge("vre_bridge.active")
        .with_description(
            "1 when the VRE bridge is active, 0 when it is not configured, its configuration is invalid or it could not be built",
        )
        .with_callback(move |observer| observer.observe(value, &[]))
        .build();
}
