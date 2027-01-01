//! The deletion of replaced generations whose hour is over, every [`EXPIRE_EVERY`]: without it a
//! replaced generation would stay until its project's next refresh or the next nightly run, and a
//! burst of refreshes could fill the output locations until then.

use std::sync::Arc;
use std::time::Duration;

use tracing::{debug, error};
use vre_bridge_store::Lock;

use crate::bridge::{log_recovery, Active};
use crate::withhold::spawn_blocking;

/// How often the expired replaced generations are deleted.
pub(crate) const EXPIRE_EVERY: Duration = Duration::from_secs(60);

/// What one pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Expiry {
    /// Every allowlisted project was recovered; this many generations were deleted.
    Done { deleted: usize },
    /// A nightly run or a refresh holds the lock; the pass is skipped.
    LockHeld,
    /// The lock could not be taken, or the pass did not finish; logged.
    Failed,
}

impl Active {
    /// Takes the lock without waiting and, if no one holds it, recovers every allowlisted
    /// project at the clock's now: the one path that deletes a replaced generation, so one goes
    /// once its line in the replacement record is more than an hour old. A held lock skips the
    /// pass, so it never runs beside a refresh.
    /// Its deletions are logged as recovery's are.
    pub(crate) async fn expire_replaced(&self) -> Expiry {
        let path = self.settings.lock_file.clone();
        let subtrees = self.subtrees.clone();
        let shortcodes = self.allowlist().shortcodes();
        let clock = Arc::clone(&self.clock);
        let done = spawn_blocking(move || {
            let Some(_lock) = Lock::try_acquire(&path)? else {
                return Ok(None);
            };
            Ok::<_, vre_bridge_store::StoreError>(Some(subtrees.recover(&shortcodes, clock.now())))
        })
        .await;
        match done {
            Ok(Ok(Some(recovered))) => {
                log_recovery(&recovered);
                Expiry::Done { deleted: recovered.deleted_generations }
            }
            Ok(Ok(None)) => {
                debug!("the lock is held; the expired replaced generations wait for the next pass");
                Expiry::LockHeld
            }
            Ok(Err(e)) => {
                error!(error = %e, "the lock cannot be taken; the expired replaced generations are not deleted");
                Expiry::Failed
            }
            Err(join) => {
                error!(
                    panicked = join.is_panic(),
                    "deleting the expired replaced generations did not finish"
                );
                Expiry::Failed
            }
        }
    }
}

/// Runs [`Active::expire_replaced`] every `period`, the first one `period` after the start, so it
/// does not take the lock from the start-time recovery; runs until its task is dropped.
pub(crate) async fn expire_every(active: Arc<Active>, period: Duration) {
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        active.expire_replaced().await;
    }
}
