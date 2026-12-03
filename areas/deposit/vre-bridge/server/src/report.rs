//! What a refresh reports once it has ended: the outcome line and the metrics, meter scope
//! [`METER_SCOPE`]. Every attribute value comes from the allowlist, a shortcode directory of a
//! subtree or a fixed set, so the series stay few.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use opentelemetry::metrics::{Counter, Histogram, Meter};
use opentelemetry::KeyValue;
use vre_bridge_core::{Outcome, ServerId};
use vre_bridge_store::{Online, OnlineSizes};

/// The meter scope of the bridge's instruments.
pub const METER_SCOPE: &str = "vre_bridge";

/// The `server` attribute of a removal, whose allowlist entry is gone: not a server id
/// (`[a-z0-9-]{1,32}`), so it names no configured server.
pub(crate) const NO_SERVER: &str = "(none)";

/// Upper bucket bounds of `vre_bridge.refresh.duration`, in seconds: a second to two hours.
const DURATION_BOUNDS: [f64; 12] = [
    1.0, 5.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0, 3600.0, 7200.0,
];

/// Upper bucket bounds of `vre_bridge.refresh.size`, in bytes: 1 MiB to 64 GiB, by fours.
const SIZE_BOUNDS: [f64; 9] = [
    1_048_576.0,
    4_194_304.0,
    16_777_216.0,
    67_108_864.0,
    268_435_456.0,
    1_073_741_824.0,
    4_294_967_296.0,
    17_179_869_184.0,
    68_719_476_736.0,
];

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

/// The outcome line alone: info for a success, warning for a refusal, error for a failure.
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
                    outcome = r.outcome.as_str(),
                    reason = r.outcome.reason(),
                    duration_secs = r.duration.as_secs_f64(),
                    dump_bytes = r.sizes.map(|s| s.dump),
                    unpacked_bytes = r.sizes.map(|s| s.unpacked),
                    snapshot_bytes = r.sizes.map(|s| s.snapshot),
                    media_bytes = r.sizes.map(|s| s.media),
                    $message
                )
            };
        }
        match r.outcome {
            Outcome::Unchanged | Outcome::Refreshed => outcome_line!(info, "refresh ended"),
            Outcome::Refused(_) => outcome_line!(warn, "refresh ended"),
            Outcome::Failed(_) => outcome_line!(error, "refresh ended"),
            Outcome::Removed => outcome_line!(warn, "project withdrawn: it is no longer allowlisted"),
        }
    }
}

/// The outcome line, as [`LogReport`] writes it, and the metrics: the counter
/// `vre_bridge.refresh.outcomes` and the histogram `vre_bridge.refresh.duration` by `project`,
/// `server` and `outcome` (a removal counts with `server` [`NO_SERVER`] and has no duration), and
/// for a refreshed project the histogram `vre_bridge.refresh.size` by `project` and `kind`
/// (`dump`, `unpacked`, `snapshot`, `media`).
///
/// It also holds what each project has online, fed by [`Report::online`] and the refresh reports,
/// for the observable gauges `vre_bridge.project.online`, `.last_check`, `.last_write` and
/// `.online_size`, whose callbacks read that map alone and never the file system.
pub(crate) struct OtelReport {
    outcomes: Counter<u64>,
    duration: Histogram<f64>,
    size: Histogram<u64>,
    projects: Projects,
}

type Projects = Arc<Mutex<BTreeMap<String, ProjectState>>>;

/// One gauge point: its value and attributes.
type Point = (u64, Vec<KeyValue>);

/// What the gauges show of one project; times are seconds since the epoch.
#[derive(Debug, Clone, Copy, Default)]
struct ProjectState {
    status: Status,
    /// The last refresh that ended `unchanged` or `refreshed`, or the token's write time; held in
    /// memory only.
    last_check: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default)]
enum Status {
    /// Not reported yet: no point at all.
    #[default]
    Unknown,
    /// Reported without a valid pair of tokens.
    Offline,
    /// Online; `sizes` is `None` when the generation could not be measured.
    Online { last_write: u64, sizes: Option<OnlineSizes> },
}

fn epoch_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn epoch_secs_utc(time: DateTime<Utc>) -> u64 {
    u64::try_from(time.timestamp()).unwrap_or(0)
}

/// Registers the gauge `name` on `meter`; its callback observes `points` of each known project,
/// and nothing if the map's lock is poisoned.
fn project_gauge(
    meter: &Meter,
    projects: &Projects,
    name: &'static str,
    description: &'static str,
    unit: Option<&'static str>,
    points: fn(&str, &ProjectState) -> Vec<Point>,
) {
    let projects = Arc::clone(projects);
    let builder = meter.u64_observable_gauge(name).with_description(description);
    let builder = match unit {
        Some(unit) => builder.with_unit(unit),
        None => builder,
    };
    builder
        .with_callback(move |observer| {
            let Ok(projects) = projects.lock() else {
                return;
            };
            for (project, state) in projects.iter() {
                for (value, attributes) in points(project, state) {
                    observer.observe(value, &attributes);
                }
            }
        })
        .build();
}

fn project_attr(project: &str) -> Vec<KeyValue> {
    vec![KeyValue::new("project", project.to_owned())]
}

impl OtelReport {
    /// The instruments on `meter`. Made after the process's meter provider is installed, since
    /// instruments made before stay no-ops.
    pub(crate) fn new(meter: &Meter) -> Self {
        let projects = Projects::default();
        project_gauge(
            meter,
            &projects,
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
            &projects,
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
            &projects,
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
            &projects,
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
            projects,
            outcomes: meter
                .u64_counter("vre_bridge.refresh.outcomes")
                .with_description("Refreshes ended, and projects withdrawn, by outcome")
                .build(),
            duration: meter
                .f64_histogram("vre_bridge.refresh.duration")
                .with_description("How long a refresh took, from its start or first try to its end")
                .with_unit("s")
                .with_boundaries(DURATION_BOUNDS.to_vec())
                .build(),
            size: meter
                .u64_histogram("vre_bridge.refresh.size")
                .with_description("What a successful refresh handled: the dump, its unpacked entries, the snapshot, the media generation")
                .with_unit("By")
                .with_boundaries(SIZE_BOUNDS.to_vec())
                .build(),
        }
    }
}

impl Report for OtelReport {
    fn refresh(&self, r: &RefreshReport) {
        LogReport.refresh(r);
        let project = KeyValue::new("project", r.project.clone());
        let server = r.server.as_ref().map_or(NO_SERVER, ServerId::as_str).to_owned();
        let attributes = [
            project.clone(),
            KeyValue::new("server", server),
            KeyValue::new("outcome", r.outcome.as_str()),
        ];
        self.outcomes.add(1, &attributes);
        if r.outcome != Outcome::Removed {
            self.duration.record(r.duration.as_secs_f64(), &attributes);
        }
        if let Some(sizes) = r.sizes {
            for (kind, bytes) in [
                ("dump", sizes.dump),
                ("unpacked", sizes.unpacked),
                ("snapshot", sizes.snapshot),
                ("media", sizes.media),
            ] {
                self.size.record(bytes, &[project.clone(), KeyValue::new("kind", kind)]);
            }
        }
        self.track_refresh(r);
    }

    fn online(&self, project: &str, online: Option<Online>) {
        let Ok(mut projects) = self.projects.lock() else {
            return;
        };
        let state = projects.entry(project.to_owned()).or_default();
        match online {
            None => state.status = Status::Offline,
            Some(online) => {
                let written = epoch_secs(online.written_at);
                state.status = Status::Online { last_write: written, sizes: online.sizes };
                state.last_check = Some(state.last_check.map_or(written, |at| at.max(written)));
            }
        }
    }
}

impl OtelReport {
    /// Moves the project's gauges on with a refresh report.
    fn track_refresh(&self, r: &RefreshReport) {
        let Ok(mut projects) = self.projects.lock() else {
            return;
        };
        let ended = epoch_secs_utc(r.ended_at);
        match (r.outcome, r.sizes) {
            (Outcome::Removed, _) => {
                projects.remove(&r.project);
            }
            (Outcome::Refreshed, Some(sizes)) => {
                let state = projects.entry(r.project.clone()).or_default();
                state.status = Status::Online {
                    last_write: ended,
                    sizes: Some(OnlineSizes { sync: sizes.snapshot, media: sizes.media }),
                };
                state.last_check = Some(ended);
            }
            (Outcome::Unchanged, _) => {
                let state = projects.entry(r.project.clone()).or_default();
                if !matches!(state.status, Status::Offline) {
                    state.last_check = Some(ended);
                }
            }
            _ => {}
        }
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
            "1 when the VRE bridge is active, 0 when it is not configured or its configuration is invalid",
        )
        .with_callback(move |observer| observer.observe(value, &[]))
        .build();
}
