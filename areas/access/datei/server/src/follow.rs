//! Following the files port's announcements: what [`crate::Datei::activate`] runs after start-up,
//! on the same thread, until the shutdown.
//!
//! One thread runs every build, so builds never overlap, and the announcements that queued up
//! during one are handled in one round, one build per project. An announced project is rebuilt in
//! place: its served model is dropped before the build, so it answers 503 until the new one is
//! loaded, and no project's old and new model take disk side by side. A port error other than a
//! definite absence keeps what is served, as nothing is dropped before the port gave the project;
//! only `UnknownProject` or a missing `datei.toml` withdraws a project. The full rules are in
//! `docs/src/datei/operations.md`, *Following announcements*; the retry delay is the host's
//! (`DateiConfig::from_env`).

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use datei_ports::{ChangeListener, Shortcode};
use tokio::runtime::Handle;

use crate::activation::{chain, elapsed_ms, panic_message, Activation, BuildOutcome};
use crate::serve::{ProjectState, Standing};

/// The listener [`crate::Datei::activate`] subscribes: it hands each shortcode, with when it was
/// announced, to the thread and returns.
pub(crate) struct Announcements(pub(crate) Sender<(Shortcode, Instant)>);

impl ChangeListener for Announcements {
    fn changed(&self, shortcode: &Shortcode) {
        // Fails only once the thread is gone, and then nobody is left to follow.
        let _ = self.0.send((shortcode.clone(), Instant::now()));
    }
}

/// How long the thread waits for an announcement before it looks at the shutdown flag again. The
/// sender lives in the port's adapter, which may outlive the shutdown, so the flag is the shutdown
/// signal; a disconnection only means nothing is left to follow.
const WAKE: Duration = Duration::from_millis(250);

/// Why a project is handled in a round.
#[derive(Debug, Clone, Copy)]
enum Cause {
    /// Announced at this instant.
    Announced(Instant),
    /// Its announced attempt failed; this is the one more try.
    Retry,
}

/// Handles the announcements on `announced` until the shutdown flag is set or every sender is
/// gone. A failed attempt is tried once more `retry_after` later. Each round runs in its own
/// `catch_unwind`, so a panic ends that round alone, and its announced projects are tried once more
/// as a failed attempt is.
pub(crate) fn run(activation: &Activation, announced: &Receiver<(Shortcode, Instant)>, retry_after: Duration) {
    let Ok(runtime) = Handle::try_current() else {
        tracing::error!("DaTEI's follow runs outside a Tokio runtime; no announcement is followed");
        return;
    };
    let mut follow = Follow { activation, runtime, retry_after, retries: BTreeMap::new() };
    loop {
        if activation.shutdown.load(Ordering::Relaxed) {
            return;
        }
        let first = match announced.recv_timeout(WAKE) {
            Ok(first) => Some(first),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                tracing::info!("DaTEI's files port dropped its listener; no further announcement is followed");
                return;
            }
        };
        let mut round: BTreeMap<Shortcode, Cause> = BTreeMap::new();
        for (shortcode, at) in first.into_iter().chain(announced.try_iter()) {
            match round.get(&shortcode) {
                Some(Cause::Announced(seen)) if *seen >= at => {}
                _ => {
                    round.insert(shortcode, Cause::Announced(at));
                }
            }
        }
        let now = Instant::now();
        let due: Vec<Shortcode> = follow
            .retries
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(shortcode, _)| shortcode.clone())
            .collect();
        for shortcode in due {
            follow.retries.remove(&shortcode);
            round.entry(shortcode).or_insert(Cause::Retry);
        }
        if round.is_empty() {
            continue;
        }
        let in_round: Vec<Shortcode> = round.keys().cloned().collect();
        let announced_now: Vec<Shortcode> = round
            .iter()
            .filter(|(_, cause)| matches!(cause, Cause::Announced(_)))
            .map(|(shortcode, _)| shortcode.clone())
            .collect();
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| follow.round(round))) {
            tracing::error!(
                panic = %panic_message(&*payload),
                retry_after_secs = follow.retry_after.as_secs(),
                "a round of DaTEI's follow panicked; the round's announced projects are tried once more later"
            );
            // A project the round dropped to pending is built by nothing now: it is failed, as at
            // start-up, until its retry or next announcement.
            for shortcode in &in_round {
                if activation.state.standing(shortcode) == Standing::Unserved {
                    drop(activation.state.set(shortcode, ProjectState::Failed));
                }
            }
            if let Some(at) = retry_at(follow.retry_after) {
                for shortcode in announced_now {
                    follow.retries.insert(shortcode, at);
                }
            }
        }
    }
}

struct Follow<'a, 'b> {
    activation: &'a Activation<'b>,
    runtime: Handle,
    retry_after: Duration,
    /// The projects to try once more, and when.
    retries: BTreeMap<Shortcode, Instant>,
}

impl Follow<'_, '_> {
    fn round(&mut self, round: BTreeMap<Shortcode, Cause>) {
        let Some(first) = round.keys().next() else {
            return;
        };
        if self.activation.state.standing(first) == Standing::NotDiscovered {
            tracing::info!("DaTEI never listed its projects; an announcement runs start-up again");
            self.activation.run();
            return;
        }
        for (shortcode, cause) in round {
            if self.activation.shutdown.load(Ordering::Relaxed) {
                return;
            }
            self.handle(&shortcode, cause);
        }
    }

    fn handle(&mut self, shortcode: &Shortcode, cause: Cause) {
        let state = self.activation.state;
        if let Cause::Announced(at) = cause {
            if self.activation.build_started(shortcode).is_some_and(|started| started > at) {
                tracing::debug!(project_id = %shortcode, "the project was built since its announcement");
                return;
            }
            // A pending retry left in place would rebuild the project again after this attempt.
            self.retries.remove(shortcode);
        }
        if self.activation.marker_failed(shortcode) {
            tracing::warn!(
                project_id = %shortcode,
                "an announced project is not built: its last builds were interrupted; it is not built until its \
                 marker is deleted and DaTEI restarted"
            );
            return;
        }
        let standing = state.standing(shortcode);
        let pinned = catch_unwind(AssertUnwindSafe(|| self.activation.pin(shortcode)));
        let pinned = match pinned {
            Ok(Ok(pinned)) => pinned,
            Ok(Err(error)) if error.is_gone() => {
                if standing != Standing::Unknown {
                    drop(state.withdraw(shortcode));
                    tracing::warn!(
                        project_id = %shortcode,
                        "the port has no such project or it has no datei.toml: it is withdrawn and answers 404"
                    );
                }
                return;
            }
            Ok(Err(error)) => return self.keep(shortcode, cause, &chain(error.port_error())),
            Err(payload) => {
                return self.keep(shortcode, cause, &format!("the port panicked: {}", panic_message(&*payload)))
            }
        };
        if state.add_pending(shortcode) {
            tracing::info!(project_id = %shortcode, "an announced project is added; it answers 503 until built");
        } else {
            // In place: the served model goes before the build, so disk holds one model of the
            // project at a time; its file is deleted once its last reader drops it.
            drop(state.set(shortcode, ProjectState::Pending));
        }
        match cause {
            Cause::Announced(_) => {
                tracing::info!(project_id = %shortcode, "an announced project is rebuilt; it answers 503 until built")
            }
            Cause::Retry => tracing::info!(project_id = %shortcode, "a failed announced project is tried once more"),
        }
        let started = Instant::now();
        match self.activation.activate_project(shortcode, &self.runtime, Some(pinned)) {
            BuildOutcome::Built(project) => {
                drop(state.set(shortcode, ProjectState::Ready(Arc::new(project))));
                tracing::info!(
                    project_id = %shortcode,
                    elapsed_ms = elapsed_ms(started),
                    "the rebuilt model is served"
                );
            }
            BuildOutcome::Cancelled => {}
            BuildOutcome::Failed => {
                drop(state.set(shortcode, ProjectState::Failed));
                tracing::error!(project_id = %shortcode, "the announced rebuild failed; the project answers 503");
                self.retry_later(shortcode, cause);
            }
        }
    }

    /// Keeps what is served when the port cannot give the project, and tries it once more later.
    fn keep(&mut self, shortcode: &Shortcode, cause: Cause, reason: &str) {
        tracing::warn!(
            project_id = %shortcode,
            reason,
            "the port cannot give the announced project; a served model stays served"
        );
        self.retry_later(shortcode, cause);
    }

    /// Schedules the one more try of a failed announced attempt; a failed retry waits for the next
    /// announcement or restart.
    fn retry_later(&mut self, shortcode: &Shortcode, cause: Cause) {
        match cause {
            Cause::Announced(_) => {
                let Some(at) = retry_at(self.retry_after) else {
                    return;
                };
                self.retries.insert(shortcode.clone(), at);
                tracing::info!(
                    project_id = %shortcode,
                    retry_after_secs = self.retry_after.as_secs(),
                    "the project is tried once more later"
                );
            }
            Cause::Retry => tracing::warn!(
                project_id = %shortcode,
                "the project's retry failed too; it stays as it is until the next announcement or restart"
            ),
        }
    }
}

/// When a retry `retry_after` from now is due, or `None`, logged, when that instant is beyond what
/// `Instant` holds (a `MEDIA_POLL_SECS` of centuries): adding it would panic outside a round's
/// guard and end the follow.
fn retry_at(retry_after: Duration) -> Option<Instant> {
    let at = Instant::now().checked_add(retry_after);
    if at.is_none() {
        tracing::warn!(
            retry_after_secs = retry_after.as_secs(),
            "the retry delay is too long to schedule; the project is not tried once more"
        );
    }
    at
}
