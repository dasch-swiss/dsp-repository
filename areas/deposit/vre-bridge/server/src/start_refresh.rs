use std::sync::{Arc, PoisonError};

use tracing::{error, info, warn, Instrument as _};
use vre_bridge_core::{AllowlistEntry, Demand};
use vre_bridge_store::history::Trigger;
use vre_bridge_store::Lock;

use crate::bridge::Active;
use crate::nightly::Run;
use crate::withhold::spawn_blocking;

const CUT_SHORT_LIMIT: u32 = 3;

impl Active {
    pub(crate) async fn start_refresh(self: &Arc<Self>) {
        async {
            let Some(lock) = self.lock_waiting("the refresh at start").await else {
                return;
            };
            let mut outdated = Vec::new();
            for entry in self.allowlist().entries() {
                if self.refresher.is_outdated(&lock, entry).await {
                    outdated.push(entry.clone());
                }
            }
            if outdated.is_empty() {
                info!("every allowlisted project matches this bridge; nothing to refresh at start");
                clear(&lock).await;
                return;
            }
            let Some(cut_short) = count_start(&lock).await else {
                let skipped = outdated.into_iter().map(|entry| entry.shortcode).collect();
                *self.skipped_at_start.lock().unwrap_or_else(PoisonError::into_inner) = skipped;
                return;
            };
            let first = cut_short as usize % outdated.len();
            outdated.rotate_left(first);
            let held = self.start_running(lock);
            info!(projects = outdated.len(), "the refresh at start started");
            let run = Run { demand: Demand::IfChanged, trigger: Trigger::Start };
            self.refresh_all(&held.lock, &outdated, run).await;
            clear(&held.lock).await;
            info!("the refresh at start ended");
        }
        .instrument(tracing::info_span!("start_refresh"))
        .await;
    }

    pub(crate) async fn outdated_since_skip(&self, allowlisted: &[AllowlistEntry]) -> Vec<String> {
        let skipped = self.skipped_at_start.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let mut outdated = Vec::new();
        for entry in allowlisted.iter().filter(|entry| skipped.contains(&entry.shortcode)) {
            if self.refresher.published_matches(entry).await {
                let mut skipped = self.skipped_at_start.lock().unwrap_or_else(PoisonError::into_inner);
                skipped.retain(|shortcode| *shortcode != entry.shortcode);
            } else {
                outdated.push(entry.shortcode.clone());
            }
        }
        outdated
    }
}

async fn count_start(lock: &Arc<Lock>) -> Option<u32> {
    let lock = Arc::clone(lock);
    let counted = spawn_blocking(move || {
        let cut_short = lock.starts_cut_short();
        if cut_short >= CUT_SHORT_LIMIT {
            error!(
                cut_short,
                "the refresh at start is skipped: the last ones never ended, because deposit-server was restarted \
                 meanwhile or a refresh ran out of memory. The lines before each restart name the project; the \
                 nightly run and the next restart try again"
            );
            delete_record(&lock);
            return None;
        }
        if let Err(e) = lock.record_start(cut_short + 1) {
            warn!(error = %e, "the start record cannot be written; the refresh at start goes on uncounted");
        }
        Some(cut_short)
    });
    counted.await.unwrap_or_else(|join| {
        error!(
            panicked = join.is_panic(),
            "counting the refresh at start did not finish; it goes on uncounted"
        );
        Some(0)
    })
}

async fn clear(lock: &Arc<Lock>) {
    let lock = Arc::clone(lock);
    if let Err(join) = spawn_blocking(move || delete_record(&lock)).await {
        error!(panicked = join.is_panic(), "deleting the start record did not finish");
    }
}

fn delete_record(lock: &Lock) {
    if let Err(e) = lock.clear_starts() {
        warn!(error = %e, "the start record cannot be deleted");
    }
}
