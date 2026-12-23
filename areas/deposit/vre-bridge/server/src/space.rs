//! The free space of the bridge's locations: sampled into [`Spaces`] every [`SAMPLE_EVERY`] and
//! whenever the status page renders, and read by the gauges `vre_bridge.location.free` and
//! `vre_bridge.location.size`, whose callbacks never touch the file system.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use opentelemetry::metrics::Meter;
use opentelemetry::KeyValue;
use tracing::{info, warn};
use vre_bridge_store::{free_space, OnlineSizes, Space, StoreError};

use crate::bridge::Active;
use crate::withhold::spawn_blocking;

/// How often the sampler reads every location.
pub(crate) const SAMPLE_EVERY: Duration = Duration::from_secs(60);

/// How long a sample may block before its locations count as unreadable: `statvfs` on a stalled
/// mount does not return, and would otherwise leave the last value standing.
pub(crate) const SAMPLE_TIMEOUT: Duration = Duration::from_secs(5);

/// A location the bridge writes; its name is the gauges' `location` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Location {
    Sync,
    Media,
    Work,
}

impl Location {
    pub(crate) const ALL: [Self; 3] = [Self::Sync, Self::Media, Self::Work];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Media => "media",
            Self::Work => "work",
        }
    }
}

/// The last sample of each location, `None` for one that could not be read, and how many samples
/// still block a thread after their caller stopped waiting. Cloning shares it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Spaces {
    entries: Arc<Mutex<BTreeMap<Location, Option<Space>>>>,
    stuck: Arc<AtomicUsize>,
}

impl Spaces {
    /// The map; a poisoned lock is taken as is, since no update can panic partway.
    fn entries(&self) -> MutexGuard<'_, BTreeMap<Location, Option<Space>>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes every one of `locations` as unreadable, for `why`.
    fn set_unreadable(&self, paths: &[(Location, PathBuf)], why: &str) {
        for (location, path) in paths {
            let error = StoreError::Io {
                path: path.clone(),
                source: io::Error::new(io::ErrorKind::TimedOut, why),
            };
            self.set(*location, &Err(error));
        }
    }

    /// The last sample of `location`; `None` before the first.
    pub(crate) fn get(&self, location: Location) -> Option<Option<Space>> {
        self.entries().get(&location).copied()
    }

    /// Keeps a sample. Turning unreadable is logged once at warning, readable again once at info.
    pub(crate) fn set(&self, location: Location, sampled: &vre_bridge_store::Result<Space>) {
        let before = self.entries().insert(location, sampled.as_ref().ok().copied());
        let was_unreadable = before == Some(None);
        match sampled {
            Err(e) if !was_unreadable => {
                warn!(location = location.as_str(), error = %e, "the free space of a location cannot be read");
            }
            Ok(_) if was_unreadable => {
                info!(location = location.as_str(), "the free space of a location is readable again")
            }
            _ => {}
        }
    }
}

/// A blocking sample's progress, which its closure and its caller both update.
const RUNNING: u8 = 0;
const DONE: u8 = 1;
const ABANDONED: u8 = 2;

/// Marks a sample done when its closure returns or panics; one its caller abandoned stops
/// counting as stuck.
struct Finish {
    state: Arc<AtomicU8>,
    stuck: Arc<AtomicUsize>,
}

impl Drop for Finish {
    fn drop(&mut self) {
        if self.state.swap(DONE, Ordering::AcqRel) == ABANDONED {
            self.stuck.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl Active {
    /// Samples `locations` into [`spaces`](Self::spaces), off the runtime; the one path by which
    /// the sampler and the status page read the free space. A sample that takes longer than
    /// [`SAMPLE_TIMEOUT`] leaves its locations unreadable, and while one still blocks its thread
    /// no other is started: the locations stay unreadable until it returns.
    pub(crate) async fn sample_spaces(&self, locations: &[Location]) {
        self.sample_spaces_with(locations, free_space, SAMPLE_TIMEOUT).await;
    }

    pub(crate) async fn sample_spaces_with(
        &self,
        locations: &[Location],
        sample: fn(&Path) -> vre_bridge_store::Result<Space>,
        timeout: Duration,
    ) {
        let paths: Vec<(Location, PathBuf)> = locations
            .iter()
            .map(|&location| {
                let path = match location {
                    Location::Sync => &self.settings.sync_dir,
                    Location::Media => &self.settings.media_dir,
                    Location::Work => &self.settings.work_dir,
                };
                (location, path.clone())
            })
            .collect();
        let stuck = Arc::clone(&self.spaces.stuck);
        if stuck.load(Ordering::Acquire) > 0 {
            self.spaces.set_unreadable(&paths, "an earlier sample has not returned");
            return;
        }
        let state = Arc::new(AtomicU8::new(RUNNING));
        let finish = Finish { state: Arc::clone(&state), stuck: Arc::clone(&stuck) };
        let to_sample = paths.clone();
        let task = spawn_blocking(move || {
            let _finish = finish;
            to_sample
                .into_iter()
                .map(|(location, path)| (location, sample(&path)))
                .collect::<Vec<_>>()
        });
        match tokio::time::timeout(timeout, task).await {
            Ok(Ok(sampled)) => {
                for (location, space) in &sampled {
                    self.spaces.set(*location, space);
                }
            }
            Ok(Err(join)) => tracing::error!(panicked = join.is_panic(), "sampling the free space did not finish"),
            Err(_) => {
                // Counted before the state changes, so a closure that returns meanwhile takes it
                // back.
                stuck.fetch_add(1, Ordering::AcqRel);
                if state
                    .compare_exchange(RUNNING, ABANDONED, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    stuck.fetch_sub(1, Ordering::AcqRel);
                }
                self.spaces
                    .set_unreadable(&paths, &format!("no answer within {} s", timeout.as_secs_f32()));
            }
        }
    }
}

/// Whether a generation the size of `needed` would not fit: the free space of `sync` or `media`
/// below `needed`'s size there, or, when the two are one file system, below both sizes together.
/// A location that could not be read (`None`) is not checked.
pub(crate) fn lacks_space(sync: Option<Space>, media: Option<Space>, needed: OnlineSizes) -> bool {
    match (sync, media) {
        (Some(sync), Some(media)) if sync.device == media.device && sync.total == media.total => {
            sync.free.min(media.free) < needed.sync.saturating_add(needed.media)
        }
        (sync, media) => sync.is_some_and(|s| s.free < needed.sync) || media.is_some_and(|m| m.free < needed.media),
    }
}

/// Samples every location every `period`, the first at once; runs until its task is dropped.
pub(crate) async fn sample_every(active: Arc<Active>, period: Duration) {
    let mut tick = tokio::time::interval(period);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        active.sample_spaces(&Location::ALL).await;
    }
}

/// The observable gauges `vre_bridge.location.free` and `vre_bridge.location.size` on `meter`,
/// one point per readable location, attribute `location`. Their callbacks read `spaces` alone.
pub(crate) fn observe_locations(meter: &Meter, spaces: &Spaces) {
    location_gauge(
        meter,
        spaces,
        "vre_bridge.location.free",
        "The bytes an unprivileged process may still write on the location's file system",
        |space| space.free,
    );
    location_gauge(
        meter,
        spaces,
        "vre_bridge.location.size",
        "The size in bytes of the location's file system",
        |space| space.total,
    );
}

fn location_gauge(
    meter: &Meter,
    spaces: &Spaces,
    name: &'static str,
    description: &'static str,
    value: fn(&Space) -> u64,
) {
    let spaces = spaces.clone();
    meter
        .u64_observable_gauge(name)
        .with_description(description)
        .with_unit("By")
        .with_callback(move |observer| {
            for (location, space) in spaces.entries().iter() {
                if let Some(space) = space {
                    observer.observe(value(space), &[KeyValue::new("location", location.as_str())]);
                }
            }
        })
        .build();
}
