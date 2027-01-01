//! [`Activity`]: what this process runs now under the lock, for the status page, and the holder
//! that set it. An operator's refresh in another process is not in it.

use std::sync::{Arc, Mutex, PoisonError};

use chrono::{DateTime, Utc};
use vre_bridge_store::Lock;

use crate::bridge::Active;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Activity {
    #[default]
    Idle,
    /// A nightly run that holds the lock, and the project it refreshes, if any.
    Nightly {
        since: DateTime<Utc>,
        project: Option<String>,
    },
    Start {
        since: DateTime<Utc>,
        project: Option<String>,
    },
    /// A member's refresh of `project` from the page, started by the member named `name`.
    Page {
        since: DateTime<Utc>,
        project: String,
        name: String,
    },
}

impl Activity {
    /// When what runs started; `None` when idle.
    pub(crate) fn since(&self) -> Option<DateTime<Utc>> {
        match self {
            Self::Nightly { since, .. } | Self::Start { since, .. } | Self::Page { since, .. } => Some(*since),
            Self::Idle => None,
        }
    }
}

/// What runs now, and the holder that set it: each holder resets only its own activity, so a
/// holder that drops after the next one took the lock leaves that one's in place.
#[derive(Debug, Default)]
pub(crate) struct Current {
    activity: Activity,
    holder: u64,
}

/// The lock of what runs, held with its [`Activity`]. Fields drop in order, so the lock is
/// released before the page reads idle, as long as `lock` is the last clone: every refresh that
/// clones it is awaited.
#[must_use = "dropping it releases the lock"]
pub(crate) struct Held {
    pub(crate) lock: Arc<Lock>,
    _idle: IdleOnDrop,
}

/// Resets the activity to idle when dropped, on a return, an early return or a panic alike,
/// unless another holder has set it since.
struct IdleOnDrop {
    current: Arc<Mutex<Current>>,
    holder: u64,
}

impl Drop for IdleOnDrop {
    fn drop(&mut self) {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if current.holder == self.holder {
            current.activity = Activity::Idle;
        }
    }
}

impl Active {
    /// What runs now.
    pub(crate) fn activity(&self) -> Activity {
        self.activity.lock().unwrap_or_else(PoisonError::into_inner).activity.clone()
    }

    /// Sets what runs while `lock` is held, until the result drops.
    fn running(&self, lock: Arc<Lock>, activity: Activity) -> Held {
        let mut current = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
        current.holder = current.holder.wrapping_add(1);
        current.activity = activity;
        let idle = IdleOnDrop { current: Arc::clone(&self.activity), holder: current.holder };
        Held { lock, _idle: idle }
    }

    /// Marks the nightly run that holds `lock` as running from now until the result drops.
    pub(crate) fn nightly_running(&self, lock: Arc<Lock>) -> Held {
        self.running(lock, Activity::Nightly { since: self.clock.now(), project: None })
    }

    pub(crate) fn start_running(&self, lock: Arc<Lock>) -> Held {
        self.running(lock, Activity::Start { since: self.clock.now(), project: None })
    }

    /// Marks a member's page refresh of `project`, which holds `lock`, as running from now until
    /// the result drops.
    pub(crate) fn page_running(&self, lock: Arc<Lock>, project: &str, name: &str) -> Held {
        let page = Activity::Page {
            since: self.clock.now(),
            project: project.to_owned(),
            name: name.to_owned(),
        };
        self.running(lock, page)
    }

    /// The project the nightly run or the refresh at start refreshes now, `None` between projects.
    pub(crate) fn now_at(&self, now_at: Option<&str>) {
        let mut current = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
        if let Activity::Nightly { project, .. } | Activity::Start { project, .. } = &mut current.activity {
            *project = now_at.map(str::to_owned);
        }
    }
}
