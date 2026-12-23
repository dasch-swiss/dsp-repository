//! When the nightly runs happen: the next `EDITOR_VRE_BRIDGE_NIGHTLY_AT` in
//! `EDITOR_VRE_BRIDGE_TIME_ZONE`, always in the future, so a missed run is never caught up.

use std::sync::Arc;

use jiff::civil::{DateTime, Time};
use jiff::tz::{AmbiguousOffset, TimeZone, TimeZoneDatabase};
use jiff::{SignedDuration, Timestamp, ToSpan as _};
use tracing::{error, info};

use crate::bridge::Active;
use crate::withhold::spawn;

/// How far a local time in a daylight-saving gap is moved forward per step until it exists.
const GAP_STEP: SignedDuration = SignedDuration::from_mins(15);

/// More steps than any gap of a real time zone needs.
const GAP_STEPS: usize = 24 * 4;

/// The first nightly run strictly after `now`: `at` on the local date of `now` or a later one. A
/// local time that occurs twice takes its first occurrence; one that does not occur is moved
/// forward by [`GAP_STEP`] until it does. `None` only past jiff's range.
pub(crate) fn next_run(now: Timestamp, at: Time, time_zone: &TimeZone) -> Option<Timestamp> {
    let today = time_zone.to_datetime(now).date();
    today
        .series(1.day())
        .take(3)
        .filter_map(|day| instant(day.to_datetime(at), time_zone))
        .find(|t| *t > now)
}

fn instant(mut local: DateTime, time_zone: &TimeZone) -> Option<Timestamp> {
    for _ in 0..=GAP_STEPS {
        let candidate = time_zone.to_ambiguous_timestamp(local);
        match candidate.offset() {
            AmbiguousOffset::Gap { .. } => local = local.checked_add(GAP_STEP).ok()?,
            AmbiguousOffset::Unambiguous { .. } | AmbiguousOffset::Fold { .. } => return candidate.earlier().ok(),
        }
    }
    None
}

pub(crate) fn time_zone(name: &str) -> Option<TimeZone> {
    let time_zone = TimeZoneDatabase::bundled().get(name).ok()?;
    (time_zone.iana_name() == Some(name) && name != "Factory").then_some(time_zone)
}

/// Runs the nightly runs forever, each as its own task awaited to its end: a panicking run is
/// logged and the next night still runs.
pub(crate) async fn run(active: Arc<Active>) {
    loop {
        let Some(next) = next_run(active.clock.now(), active.settings.nightly_at, &active.time_zone) else {
            error!("no next nightly run can be computed; the VRE bridge schedules no more runs");
            return;
        };
        info!(at = %shared_instant::utc_millis(next), "the next nightly run is scheduled");
        active.sleep_until(next).await;
        // The scheduled date, not the date the run gets the lock on: a run that waits past
        // midnight still records the night it belongs to.
        let date = active.time_zone.to_datetime(next).date();
        let pass = spawn({
            let active = Arc::clone(&active);
            async move { active.nightly_run(date).await }
        });
        if let Err(join) = pass.await {
            error!(
                date = %date,
                panicked = join.is_panic(),
                "the nightly run did not finish; the next one is scheduled as usual"
            );
        }
    }
}
