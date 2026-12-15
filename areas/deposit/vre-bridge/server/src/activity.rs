//! [`Activity`]: what this process runs now under the lock, for the status page. An operator's
//! refresh in another process is not in it.

use std::sync::{Arc, Mutex, PoisonError};

use chrono::{DateTime, Utc};
use vre_bridge_store::Lock;

use crate::bridge::Active;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Activity {
    #[default]
    Idle,
    /// A nightly run that holds the lock, and the project it refreshes, if any.
    Nightly { since: DateTime<Utc>, project: Option<String> },
}

/// The nightly run's lock, held with its [`Activity`]. Fields drop in order, so the lock is
/// released before the page reads idle, as long as `lock` is the last clone: every refresh that
/// clones it is awaited, so this holds on a return or a panic, but not if the run is cancelled.
pub(crate) struct NightlyHeld<'a> {
    pub(crate) lock: Arc<Lock>,
    _idle: IdleOnDrop<'a>,
}

/// Resets the activity to idle when dropped, on a return, an early return or a panic alike.
struct IdleOnDrop<'a>(&'a Mutex<Activity>);

impl Drop for IdleOnDrop<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Activity::Idle;
    }
}

impl Active {
    /// What runs now.
    pub(crate) fn activity(&self) -> Activity {
        self.activity.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn set_activity(&self, activity: Activity) {
        *self.activity.lock().unwrap_or_else(PoisonError::into_inner) = activity;
    }

    /// Marks the nightly run that holds `lock` as running from now until the result drops.
    pub(crate) fn nightly_running(&self, lock: Arc<Lock>) -> NightlyHeld<'_> {
        self.set_activity(Activity::Nightly { since: self.clock.now(), project: None });
        NightlyHeld { lock, _idle: IdleOnDrop(&self.activity) }
    }

    /// The project the running nightly run refreshes now, `None` between projects.
    pub(crate) fn nightly_at(&self, now_at: Option<&str>) {
        let mut activity = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
        if let Activity::Nightly { project, .. } = &mut *activity {
            *project = now_at.map(str::to_owned);
        }
    }
}
