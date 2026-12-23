//! The metrics, read through an `SdkMeterProvider` whose periodic reader pushes to a test
//! exporter on `force_flush`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use opentelemetry::metrics::MeterProvider as _;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData, ResourceMetrics};
use opentelemetry_sdk::metrics::exporter::PushMetricExporter;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider, Temporality};
use vre_bridge_core::{FailureReason, Outcome, RawSettings, RefusalReason, ServerId};

use crate::ledger::{Ledgered, ProjectLedger};
use crate::report::{OtelReport, METER_SCOPE, NO_SERVER};
use crate::test_support::{lines_of, logs, Dirs};
use crate::{Online, OnlineSizes, RefreshReport, RefreshSizes, Report, Trigger, VreBridge};

/// One exported point: the instrument, its attributes, and its value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Point {
    name: String,
    pub(crate) attributes: BTreeMap<String, String>,
    pub(crate) value: f64,
}

/// Keeps the points of the bridge's scope from the last export.
#[derive(Clone, Default)]
pub(crate) struct Exported(Arc<Mutex<Vec<Point>>>);

impl Exported {
    pub(crate) fn points(&self, name: &str) -> Vec<Point> {
        self.0.lock().unwrap().iter().filter(|p| p.name == name).cloned().collect()
    }
}

fn attributes<'a>(kvs: impl Iterator<Item = &'a opentelemetry::KeyValue>) -> BTreeMap<String, String> {
    kvs.map(|kv| (kv.key.to_string(), kv.value.to_string())).collect()
}

impl PushMetricExporter for Exported {
    fn export(&self, metrics: &ResourceMetrics) -> impl std::future::Future<Output = OTelSdkResult> + Send {
        let mut points = Vec::new();
        for scope in metrics.scope_metrics().filter(|s| s.scope().name() == METER_SCOPE) {
            for metric in scope.metrics() {
                let name = metric.name().to_owned();
                let mut point = |attributes, value| {
                    points.push(Point { name: name.clone(), attributes, value });
                };
                match metric.data() {
                    AggregatedMetrics::U64(MetricData::Sum(sum)) => {
                        for p in sum.data_points() {
                            point(attributes(p.attributes()), p.value() as f64);
                        }
                    }
                    AggregatedMetrics::U64(MetricData::Gauge(gauge)) => {
                        for p in gauge.data_points() {
                            point(attributes(p.attributes()), p.value() as f64);
                        }
                    }
                    // A refresh's duration and sizes go to its log line alone: no histogram.
                    other => panic!("unexpected data for {name}: {other:?}"),
                }
            }
        }
        *self.0.lock().unwrap() = points;
        std::future::ready(Ok(()))
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
        Ok(())
    }

    fn temporality(&self) -> Temporality {
        Temporality::Cumulative
    }
}

pub(crate) fn provider() -> (SdkMeterProvider, Exported) {
    let exported = Exported::default();
    let reader = PeriodicReader::builder(exported.clone()).build();
    (SdkMeterProvider::builder().with_reader(reader).build(), exported)
}

/// `OtelReport` over a ledger that every report writes first, as an active bridge has it.
fn otel(meter: &opentelemetry::metrics::Meter) -> Ledgered {
    let ledger = ProjectLedger::default();
    let inner = std::sync::Arc::new(OtelReport::new(meter, &ledger));
    Ledgered { ledger, inner }
}

fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

/// When every report of [`report`] ended.
const ENDED: &str = "2026-11-20T02:10:00Z";

fn report(project: &str, outcome: Outcome, sizes: Option<RefreshSizes>) -> RefreshReport {
    RefreshReport {
        project: project.to_owned(),
        server: (outcome != Outcome::Removed).then(|| ServerId::parse("prod").unwrap()),
        outcome,
        duration: Duration::from_secs(90),
        ended_at: ENDED.parse().unwrap(),
        sizes,
        left_out: None,
        trigger: crate::Trigger::Nightly,
        event_key: None,
    }
}

#[test]
fn test_otel_report_refreshed_and_failed_counted() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    let sizes = RefreshSizes { dump: 3_000, unpacked: 4_000, snapshot: 2_000, media: 1_000 };
    report_to.refresh(&report("0803", Outcome::Refreshed, Some(sizes)));
    report_to.refresh(&report("083C", Outcome::Failed(FailureReason::Busy), None));
    provider.force_flush().unwrap();

    let refreshed = labels(&[
        ("project", "0803"),
        ("server", "prod"),
        ("outcome", "refreshed"),
        ("trigger", "nightly"),
    ]);
    let failed = labels(&[
        ("project", "083C"),
        ("server", "prod"),
        ("outcome", "failed"),
        ("trigger", "nightly"),
    ]);
    let mut outcomes = exported.points("vre_bridge.refresh.outcomes");
    outcomes.sort_by(|a, b| a.attributes.cmp(&b.attributes));
    assert_eq!(
        outcomes.iter().map(|p| (&p.attributes, p.value)).collect::<Vec<_>>(),
        [(&failed, 1.0), (&refreshed, 1.0)]
    );
}

#[test]
fn test_otel_report_removed_counted_with_no_server() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    report_to.refresh(&report("0803", Outcome::Removed, None));
    provider.force_flush().unwrap();

    let outcomes = exported.points("vre_bridge.refresh.outcomes");
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    assert_eq!(
        outcomes[0].attributes,
        labels(&[
            ("project", "0803"),
            ("server", NO_SERVER),
            ("outcome", "removed"),
            ("trigger", "nightly")
        ])
    );
}

#[test]
fn test_otel_report_counts_each_trigger_apart_and_the_outcome_line_names_it() {
    logs();
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    report_to.refresh(&report("0A21", Outcome::Unchanged, None));
    report_to.refresh(&RefreshReport {
        trigger: Trigger::Page,
        ..report("0A21", Outcome::Unchanged, None)
    });
    provider.force_flush().unwrap();

    let mut triggers: Vec<_> = exported
        .points("vre_bridge.refresh.outcomes")
        .into_iter()
        .map(|p| (p.attributes["trigger"].clone(), p.value))
        .collect();
    triggers.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(triggers, [("nightly".to_owned(), 1.0), ("page".to_owned(), 1.0)]);
    let lines = lines_of("0A21");
    for trigger in ["nightly", "page"] {
        assert!(
            lines
                .iter()
                .any(|l| l.contains("refresh ended") && l.contains(&format!("vre_bridge.trigger=\"{trigger}\""))),
            "{lines:#?}"
        );
    }
}

fn active_gauge(raw: RawSettings) -> Vec<f64> {
    let (provider, exported) = provider();
    let bridge = VreBridge::from_raw(raw, &provider.meter(METER_SCOPE), None);
    drop(bridge);
    // After the bridge is gone: the callback outlives the gauge's handle.
    provider.force_flush().unwrap();
    exported.points("vre_bridge.active").iter().map(|p| p.value).collect()
}

#[test]
fn test_active_gauge_one_for_an_active_bridge_zero_for_an_inactive_one() {
    let dirs = Dirs::new();
    assert_eq!(active_gauge(dirs.raw("0803=prod")), [1.0]);
    assert_eq!(active_gauge(RawSettings::default()), [0.0]);
    let invalid = RawSettings {
        time_zone: Some("Mars/Olympus".to_owned()),
        ..dirs.raw("0803=prod")
    };
    assert_eq!(active_gauge(invalid), [0.0]);
}

#[test]
fn test_active_gauge_zero_for_a_bridge_that_could_not_be_built() {
    let (provider, exported) = provider();
    drop(VreBridge::inactive(crate::Inactive::NotBuilt, &provider.meter(METER_SCOPE)));
    provider.force_flush().unwrap();
    let points: Vec<f64> = exported.points("vre_bridge.active").iter().map(|p| p.value).collect();
    assert_eq!(points, [0.0]);
}

// ---------------------------------------------------------------- what is online

const ONLINE: &str = "vre_bridge.project.online";
const LAST_CHECK: &str = "vre_bridge.project.last_check";
const LAST_WRITE: &str = "vre_bridge.project.last_write";
const ONLINE_SIZE: &str = "vre_bridge.project.online_size";

/// When the token that [`online`] stands for was written.
const SEEDED: &str = "2026-11-19T02:00:00Z";

/// Seconds since the epoch of an RFC 3339 time.
fn epoch(rfc3339: &str) -> f64 {
    rfc3339.parse::<chrono::DateTime<chrono::Utc>>().unwrap().timestamp() as f64
}

fn online(written_at: &str, sync: u64, media: u64) -> Online {
    let written_at = written_at.parse::<chrono::DateTime<chrono::Utc>>().unwrap().into();
    Online { written_at, sizes: Some(OnlineSizes { sync, media }) }
}

/// The gauge's points as (attributes, value), sorted by attributes.
fn gauge(exported: &Exported, name: &str) -> Vec<(BTreeMap<String, String>, f64)> {
    let mut points: Vec<_> = exported.points(name).into_iter().map(|p| (p.attributes, p.value)).collect();
    points.sort_by(|a, b| a.0.cmp(&b.0));
    points
}

/// One reported project: its last check, its last write, and its `sync` and `media` bytes.
struct Shown<'a> {
    project: &'a str,
    last_check: &'a str,
    last_write: &'a str,
    sync: u64,
    media: u64,
}

/// The gauges hold exactly `shown`, online, and `offline`, reported with no data online; both
/// given in shortcode order.
fn assert_shown(exported: &Exported, shown: &[Shown], offline: &[&str]) {
    let mut flags: Vec<_> = shown
        .iter()
        .map(|s| (labels(&[("project", s.project)]), 1.0))
        .chain(offline.iter().map(|&p| (labels(&[("project", p)]), 0.0)))
        .collect();
    flags.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(gauge(exported, ONLINE), flags, "{ONLINE}");
    let at = |pick: for<'s> fn(&'s Shown<'s>) -> &'s str| -> Vec<_> {
        shown
            .iter()
            .map(|s| (labels(&[("project", s.project)]), epoch(pick(s))))
            .collect()
    };
    assert_eq!(gauge(exported, LAST_CHECK), at(|s| s.last_check), "{LAST_CHECK}");
    assert_eq!(gauge(exported, LAST_WRITE), at(|s| s.last_write), "{LAST_WRITE}");
    let sizes: Vec<_> = shown
        .iter()
        .flat_map(|s| {
            [
                (labels(&[("project", s.project), ("location", "media")]), s.media as f64),
                (labels(&[("project", s.project), ("location", "sync")]), s.sync as f64),
            ]
        })
        .collect();
    assert_eq!(gauge(exported, ONLINE_SIZE), sizes, "{ONLINE_SIZE}");
}

#[test]
fn test_refreshed_sets_check_and_write_to_its_end_and_the_size_to_its_generations() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    let sizes = RefreshSizes { dump: 3_000, unpacked: 4_000, snapshot: 2_000, media: 1_000 };
    report_to.refresh(&report("0803", Outcome::Refreshed, Some(sizes)));
    provider.force_flush().unwrap();

    assert_shown(
        &exported,
        &[Shown {
            project: "0803",
            last_check: ENDED,
            last_write: ENDED,
            sync: 2_000,
            media: 1_000,
        }],
        &[],
    );
}

#[test]
fn test_online_seeds_check_and_write_from_the_token_and_the_size_from_its_generations() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    report_to.online("0803", Some(online(SEEDED, 2_000, 1_000)));
    provider.force_flush().unwrap();

    assert_shown(
        &exported,
        &[Shown {
            project: "0803",
            last_check: SEEDED,
            last_write: SEEDED,
            sync: 2_000,
            media: 1_000,
        }],
        &[],
    );
}

#[test]
fn test_online_without_sizes_shows_online_with_its_times_and_no_size() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    let written_at = SEEDED.parse::<chrono::DateTime<chrono::Utc>>().unwrap().into();
    report_to.online("0803", Some(Online { written_at, sizes: None }));
    provider.force_flush().unwrap();

    let project = labels(&[("project", "0803")]);
    assert_eq!(gauge(&exported, ONLINE), [(project.clone(), 1.0)]);
    assert_eq!(gauge(&exported, LAST_CHECK), [(project.clone(), epoch(SEEDED))]);
    assert_eq!(gauge(&exported, LAST_WRITE), [(project, epoch(SEEDED))]);
    assert!(gauge(&exported, ONLINE_SIZE).is_empty());
}

#[test]
fn test_unchanged_moves_the_check_alone() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    report_to.online("0803", Some(online(SEEDED, 2_000, 1_000)));
    report_to.refresh(&report("0803", Outcome::Unchanged, None));
    provider.force_flush().unwrap();

    assert_shown(
        &exported,
        &[Shown {
            project: "0803",
            last_check: ENDED,
            last_write: SEEDED,
            sync: 2_000,
            media: 1_000,
        }],
        &[],
    );
}

#[test]
fn test_refused_and_failed_change_nothing() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    report_to.online("0803", Some(online(SEEDED, 2_000, 1_000)));
    report_to.refresh(&report("0803", Outcome::Refused(RefusalReason::PublicGuard), None));
    report_to.refresh(&report("0803", Outcome::Failed(FailureReason::Busy), None));
    provider.force_flush().unwrap();

    assert_shown(
        &exported,
        &[Shown {
            project: "0803",
            last_check: SEEDED,
            last_write: SEEDED,
            sync: 2_000,
            media: 1_000,
        }],
        &[],
    );
}

#[test]
fn test_online_never_moves_the_check_back_and_replaces_write_and_size() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    report_to.refresh(&report("0803", Outcome::Unchanged, None));
    // Recovery before the next nightly run reads the token, written before the check above.
    report_to.online("0803", Some(online(SEEDED, 2_500, 1_500)));
    provider.force_flush().unwrap();

    assert_shown(
        &exported,
        &[Shown {
            project: "0803",
            last_check: ENDED,
            last_write: SEEDED,
            sync: 2_500,
            media: 1_500,
        }],
        &[],
    );
}

#[test]
fn test_a_project_found_offline_shows_as_offline_and_a_removed_one_is_no_longer_reported() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    for project in ["0801", "0802", "0803"] {
        report_to.online(project, Some(online(SEEDED, 2_000, 1_000)));
    }
    report_to.refresh(&report("0801", Outcome::Removed, None));
    report_to.online("0802", None);
    // Allowlisted, never refreshed: recovery finds no token.
    report_to.online("083C", None);
    provider.force_flush().unwrap();

    assert_shown(
        &exported,
        &[Shown {
            project: "0803",
            last_check: SEEDED,
            last_write: SEEDED,
            sync: 2_000,
            media: 1_000,
        }],
        &["0802", "083C"],
    );
}

#[test]
fn test_a_refresh_brings_an_offline_project_online() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    report_to.online("083C", None);
    let sizes = RefreshSizes { dump: 3_000, unpacked: 4_000, snapshot: 2_000, media: 1_000 };
    report_to.refresh(&report("083C", Outcome::Refreshed, Some(sizes)));
    provider.force_flush().unwrap();

    assert_shown(
        &exported,
        &[Shown {
            project: "083C",
            last_check: ENDED,
            last_write: ENDED,
            sync: 2_000,
            media: 1_000,
        }],
        &[],
    );
}

#[test]
fn test_an_offline_project_stays_offline_through_a_refusal() {
    let (provider, exported) = provider();
    let report_to = otel(&provider.meter(METER_SCOPE));
    report_to.online("083C", None);
    report_to.refresh(&report("083C", Outcome::Refused(RefusalReason::FileMapping), None));
    provider.force_flush().unwrap();

    assert_shown(&exported, &[], &["083C"]);
}

#[test]
fn test_no_project_known_reports_no_point() {
    let (provider, exported) = provider();
    let _report_to = otel(&provider.meter(METER_SCOPE));
    provider.force_flush().unwrap();

    assert_shown(&exported, &[], &[]);
}

// ---------------------------------------------------------------- free space

const FREE: &str = "vre_bridge.location.free";
const SIZE: &str = "vre_bridge.location.size";

#[tokio::test]
async fn test_the_sampler_fills_the_spaces_and_the_gauges_report_each_location_from_memory() {
    use crate::clock::FakeClock;
    use crate::space::{observe_locations, sample_every, Location};
    use crate::test_support::{FakeVre, Recording};

    let dirs = Dirs::new();
    let clock = Arc::new(FakeClock::at("2026-12-15T10:00:00Z"));
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)));
    let bridge = dirs.bridge(dirs.settings("0803=prod"), vre, Arc::new(Recording::default()), clock);
    let active = Arc::clone(bridge.active());
    let (provider, exported) = provider();
    observe_locations(&provider.meter(METER_SCOPE), &active.spaces);

    let sampler = tokio::spawn(sample_every(Arc::clone(&active), Duration::from_millis(10)));
    let all = [Location::Sync, Location::Media, Location::Work];
    tokio::time::timeout(Duration::from_secs(10), async {
        while !all.iter().all(|&location| matches!(active.spaces.get(location), Some(Some(_)))) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the sampler read every location");
    sampler.abort();
    let _ = sampler.await;

    // The callbacks read the samples: a location gone since still reports what was sampled.
    let media_total = vre_bridge_store::free_space(dirs.media.path()).unwrap().total;
    std::fs::remove_dir_all(dirs.media.path()).unwrap();
    provider.force_flush().unwrap();

    let locations = |name| -> Vec<String> {
        gauge(&exported, name)
            .into_iter()
            .map(|(attributes, _)| {
                assert_eq!(attributes.len(), 1, "{attributes:?}");
                attributes["location"].clone()
            })
            .collect()
    };
    assert_eq!(locations(FREE), ["media", "sync", "work"]);
    assert_eq!(locations(SIZE), ["media", "sync", "work"]);
    let media = labels(&[("location", "media")]);
    assert!(gauge(&exported, SIZE).contains(&(media.clone(), media_total as f64)));
    let free = gauge(&exported, FREE).into_iter().find(|(a, _)| *a == media).unwrap().1;
    assert!(free <= media_total as f64, "{free} of {media_total}");
}

#[test]
fn test_an_unreadable_location_reports_no_point() {
    use crate::space::{observe_locations, Location, Spaces};

    let (provider, exported) = provider();
    let spaces = Spaces::default();
    observe_locations(&provider.meter(METER_SCOPE), &spaces);
    let dir = crate::test_support::temp();
    spaces.set(Location::Sync, &vre_bridge_store::free_space(dir.path()));
    spaces.set(Location::Media, &vre_bridge_store::free_space(&dir.path().join("missing")));
    provider.force_flush().unwrap();

    let shown = |name| gauge(&exported, name).into_iter().map(|(a, _)| a).collect::<Vec<_>>();
    let sync = labels(&[("location", "sync")]);
    assert_eq!(shown(FREE), std::slice::from_ref(&sync));
    assert_eq!(shown(SIZE), [sync]);
}

/// A `free_space` that answers late, like `statvfs` on a stalled mount.
fn late_free_space(path: &std::path::Path) -> vre_bridge_store::Result<vre_bridge_store::Space> {
    std::thread::sleep(Duration::from_millis(500));
    vre_bridge_store::free_space(path)
}

#[tokio::test]
async fn test_a_sample_that_does_not_answer_in_time_leaves_its_location_unreadable_until_it_returns() {
    use crate::clock::FakeClock;
    use crate::space::Location;
    use crate::test_support::{FakeVre, Recording};

    let dirs = Dirs::new();
    let clock = Arc::new(FakeClock::at("2026-12-15T10:00:00Z"));
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)));
    let bridge = dirs.bridge(dirs.settings("0803=prod"), vre, Arc::new(Recording::default()), clock);
    let active = bridge.active();
    let sync = [Location::Sync];
    let in_time = Duration::from_secs(5);
    active.sample_spaces_with(&sync, vre_bridge_store::free_space, in_time).await;
    assert!(matches!(active.spaces.get(Location::Sync), Some(Some(_))));

    let started = std::time::Instant::now();
    active
        .sample_spaces_with(&sync, late_free_space, Duration::from_millis(50))
        .await;
    assert!(started.elapsed() < Duration::from_millis(400), "the caller stops waiting");
    assert_eq!(active.spaces.get(Location::Sync), Some(None), "the last value does not stand");

    // While the late sample still blocks its thread, no other starts, and the location stays
    // unreadable.
    active.sample_spaces_with(&sync, vre_bridge_store::free_space, in_time).await;
    assert_eq!(active.spaces.get(Location::Sync), Some(None));

    tokio::time::sleep(Duration::from_millis(700)).await;
    active.sample_spaces_with(&sync, vre_bridge_store::free_space, in_time).await;
    assert!(
        matches!(active.spaces.get(Location::Sync), Some(Some(_))),
        "readable once it returned"
    );
}

#[test]
fn test_an_empty_project_is_a_warning_when_it_goes_offline_and_info_while_it_stays_so() {
    logs();
    for (project, already, level) in [("08E0", false, "WARN"), ("08E1", true, "INFO")] {
        crate::LogReport.refresh(&RefreshReport {
            project: project.to_owned(),
            server: Some(ServerId::parse("prod").unwrap()),
            outcome: Outcome::Empty,
            duration: std::time::Duration::ZERO,
            ended_at: "2026-11-20T02:10:00Z".parse().unwrap(),
            sizes: None,
            left_out: Some(crate::LeftOutCount {
                of: crate::LeftOutOf::Everything { already },
                left_out: vre_bridge_lift::LeftOut { resources: 3, values: 4 },
            }),
            trigger: Trigger::Nightly,
            event_key: None,
        });

        let lines = lines_of(project);
        assert_eq!(lines.len(), 1, "{lines:?}");
        for part in [
            level,
            "refresh ended",
            "outcome=\"empty\"",
            "left_out_resources=3",
            "left_out_values=4",
        ] {
            assert!(lines[0].contains(part), "{part}: {}", lines[0]);
        }
    }
}
