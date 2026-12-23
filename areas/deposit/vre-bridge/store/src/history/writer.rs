//! The writer thread: one write connection, each entry in its own `BEGIN IMMEDIATE` transaction.

use std::collections::BTreeSet;
use std::sync::mpsc::Receiver;
use std::sync::{PoisonError, Weak};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, TransactionBehavior};

use super::{End, Event, EventKey, Inner, LeftOut};

pub(super) enum Write {
    Insert(Event),
    End(EventKey, End),
    SetLeftOut(LeftOut),
    ForgetLeftOut(String),
    Prune(DateTime<Utc>),
    CloseInterrupted(DateTime<Utc>),
}

impl Write {
    fn what(&self) -> &'static str {
        match self {
            Self::Insert(_) => "append",
            Self::End(..) => "end",
            Self::SetLeftOut(_) => "set_left_out",
            Self::ForgetLeftOut(_) => "forget_left_out",
            Self::Prune(_) => "prune",
            Self::CloseInterrupted(_) => "close_interrupted",
        }
    }

    fn apply(&self, conn: &mut Connection) -> rusqlite::Result<usize> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = match self {
            Self::Insert(event) => super::insert(&tx, event)?,
            Self::End(key, end) => super::end(&tx, key, end)?,
            Self::SetLeftOut(left_out) => super::set_left_out(&tx, left_out)?,
            Self::ForgetLeftOut(project) => super::forget_left_out(&tx, project)?,
            Self::Prune(now) => super::prune(&tx, *now)?,
            Self::CloseInterrupted(started_before) => super::close_interrupted(&tx, *started_before)?,
        };
        tx.commit()?;
        Ok(changed)
    }
}

/// Writes each entry until every sender is gone. An entry that cannot be written is dropped; the
/// first failure of each kind since the last write is logged, so a file that stays unwritable
/// does not flood the log.
pub(super) fn run(mut conn: Connection, feed: &Feed) {
    let mut logged = BTreeSet::new();
    while let Ok(write) = feed.receiver.recv() {
        match write.apply(&mut conn) {
            Ok(_) => logged.clear(),
            Err(e) => {
                let kind = format!("{:?}", e.sqlite_error_code());
                if logged.insert(kind) {
                    tracing::error!(
                        write = write.what(),
                        error = %e,
                        "a history entry could not be written and is dropped; later ones failing the same way are not logged"
                    );
                }
            }
        }
        if let Some(inner) = feed.handled.upgrade() {
            let mut pending = inner.pending.lock().unwrap_or_else(PoisonError::into_inner);
            *pending = pending.saturating_sub(1);
            inner.handled.notify_all();
        }
    }
}

/// The writer thread's end of the channel. Dropping it, on any end of the thread, closes the
/// channel and then releases every waiting [`History::flush`](super::History::flush): queued
/// entries are not written.
pub(super) struct Feed {
    receiver: Receiver<Write>,
    handled: Weak<Inner>,
}

impl Feed {
    pub(super) fn new(receiver: Receiver<Write>, handled: Weak<Inner>) -> Self {
        Self { receiver, handled }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        // The channel closes before `pending` is zeroed, so no later send is counted and lost.
        drop(std::mem::replace(&mut self.receiver, std::sync::mpsc::channel().1));
        if let Some(inner) = self.handled.upgrade() {
            *inner.pending.lock().unwrap_or_else(PoisonError::into_inner) = 0;
            inner.handled.notify_all();
        }
    }
}
