//! The bridge's history: `vre-bridge.sqlite`, one row per event, and one per project with what its
//! published generation leaves out (`areas/deposit/ADR-0005`).
//!
//! One writer thread owns the write connection, fed by a channel: a caller sends and never waits,
//! and an entry the writer cannot write is dropped and logged, so the history never holds up a
//! refresh. Every write runs in `BEGIN IMMEDIATE`, since a deferred transaction that turns into a
//! write gets `SQLITE_BUSY` at once instead of waiting. Reads open a short-lived read-only
//! connection, only on a file the writer has opened (WAL needs its `-shm` file); an async caller
//! reads in `spawn_blocking`. Two processes write the file: the server and the operator's refresh.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use rusqlite::{params, OptionalExtension as _, Row};

mod schema;
mod writer;

use writer::Write;

/// The history file's name in `EDITOR_DB_DIR`.
pub const HISTORY_FILE: &str = "vre-bridge.sqlite";

/// How long an event stays in the history; older ones go at the next [`History::prune`], and the
/// pages' reads (`recent`, `page`, `projects`) leave them out before.
pub const RETENTION: TimeDelta = TimeDelta::days(30);

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("the history database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Written by a newer release: an older one does not read it and never migrates it back.
    #[error("the history database is at schema version {found}, this build knows {known}")]
    NewerSchema { found: u32, known: u32 },
    /// The file system refused WAL, which a reader beside the writer and a second process need.
    #[error("the history database stays in {0} mode: journal_mode=WAL was refused")]
    NotWal(String),
    #[error("the history's writer thread could not be started: {0}")]
    Thread(std::io::Error),
    #[error("the history database holds a value this build does not know: {0}")]
    Unknown(String),
}

/// What started a refresh, and so who an event is attributed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Nightly,
    Start,
    /// A member on the bridge's page.
    Page,
    /// The `vre-bridge-refresh` subcommand.
    Operator,
}

impl Trigger {
    pub const ALL: [Self; 4] = [Self::Nightly, Self::Start, Self::Page, Self::Operator];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Start => "start",
            Self::Page => "page",
            Self::Operator => "operator",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == text)
    }
}

impl fmt::Display for Trigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What happened; the schema's `CHECK` names the same set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Refresh,
    RefreshRefused,
    Withdrawn,
    RemovalFailed,
    NightlyRun,
    Override,
}

impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Refresh,
        Self::RefreshRefused,
        Self::Withdrawn,
        Self::RemovalFailed,
        Self::NightlyRun,
        Self::Override,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Refresh => "refresh",
            Self::RefreshRefused => "refresh_refused",
            Self::Withdrawn => "withdrawn",
            Self::RemovalFailed => "removal_failed",
            Self::NightlyRun => "nightly_run",
            Self::Override => "override",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == text)
    }
}

/// The outcome words a row may hold; the schema's `CHECK` names the same set.
pub const OUTCOMES: [&str; 6] = ["unchanged", "refreshed", "empty", "refused", "failed", "interrupted"];

/// The key of a row opened when its event starts, by which its end closes it: the writer hands
/// back no row id. 128 random bits as hex.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EventKey(String);

impl EventKey {
    #[must_use]
    pub fn new() -> Self {
        Self(format!("{:032x}", rand::random::<u128>()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for EventKey {
    fn default() -> Self {
        Self::new()
    }
}

/// The bytes a refresh handled, as its report carries them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventSizes {
    pub dump: u64,
    pub unpacked: u64,
    pub snapshot: u64,
    pub media: u64,
}

/// An override's change as a row's `detail` holds it: `add <SC>=<server>`, `remove <SC>` or
/// `server <SC>=<from>><to>`. An override row's writer builds it with `to_detail`; the pages read
/// it with `parse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverrideDetail<'a> {
    Add { shortcode: &'a str, server: &'a str },
    Remove { shortcode: &'a str },
    Server { shortcode: &'a str, from: &'a str, to: &'a str },
}

impl<'a> OverrideDetail<'a> {
    /// The `detail` text.
    #[must_use]
    pub fn to_detail(self) -> String {
        match self {
            Self::Add { shortcode, server } => format!("add {shortcode}={server}"),
            Self::Remove { shortcode } => format!("remove {shortcode}"),
            Self::Server { shortcode, from, to } => format!("server {shortcode}={from}>{to}"),
        }
    }

    /// The change `detail` names; `None` for any other text.
    #[must_use]
    pub fn parse(detail: &'a str) -> Option<Self> {
        let (action, rest) = detail.split_once(' ')?;
        match (action, rest.split_once('=')) {
            ("add", Some((shortcode, server))) => Some(Self::Add { shortcode, server }),
            ("remove", None) => Some(Self::Remove { shortcode: rest }),
            ("server", Some((shortcode, servers))) => {
                let (from, to) = servers.split_once('>')?;
                Some(Self::Server { shortcode, from, to })
            }
            _ => None,
        }
    }
}

/// One row. `outcome` and `reason` are the outcome line's words; no field holds an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Set for a row that is opened now and closed later by [`History::end`].
    pub event_key: Option<EventKey>,
    /// When the event began.
    pub at: DateTime<Utc>,
    /// `None` while the event runs.
    pub ended_at: Option<DateTime<Utc>>,
    pub kind: Kind,
    pub trigger: Option<Trigger>,
    pub project: Option<String>,
    pub server: Option<String>,
    pub outcome: Option<String>,
    pub reason: Option<String>,
    pub duration_ms: Option<u64>,
    pub sizes: Option<EventSizes>,
    pub account_id: Option<String>,
    pub detail: Option<String>,
}

impl Event {
    /// An event of `kind` at `at`, every other field empty.
    #[must_use]
    pub fn new(kind: Kind, at: DateTime<Utc>) -> Self {
        Self {
            event_key: None,
            at,
            ended_at: None,
            kind,
            trigger: None,
            project: None,
            server: None,
            outcome: None,
            reason: None,
            duration_ms: None,
            sizes: None,
            account_id: None,
            detail: None,
        }
    }
}

/// A project's latest ended refresh, as [`History::last_outcomes`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastOutcome {
    pub project: String,
    pub outcome: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub project: String,
    pub generation: String,
    pub resources: u64,
    pub values: u64,
}

/// How an opened row ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    pub ended_at: DateTime<Utc>,
    pub outcome: Option<String>,
    pub reason: Option<String>,
    pub duration_ms: Option<u64>,
    pub sizes: Option<EventSizes>,
}

/// An instant as stored: RFC 3339 UTC to the millisecond, fixed width, so text order is time
/// order.
fn stored(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parsed(text: &str) -> Result<DateTime<Utc>, HistoryError> {
    DateTime::parse_from_rfc3339(text)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|_| HistoryError::Unknown(format!("a time {text:?}")))
}

/// The handle to an open history; cloning shares it. The writer thread ends once every clone is
/// dropped.
#[derive(Clone)]
pub struct History(Arc<Inner>);

struct Inner {
    path: PathBuf,
    sender: Sender<Write>,
    /// Entries sent and not yet handled by the writer, for [`History::flush`].
    pending: Mutex<u64>,
    handled: Condvar,
    /// Set once a send finds the writer thread ended, so that is logged once.
    ended: AtomicBool,
}

impl fmt::Debug for History {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("History").field("path", &self.0.path).finish_non_exhaustive()
    }
}

impl History {
    /// Opens the history at `path`, creating and migrating it, and starts its writer thread,
    /// whose body runs inside `run` (the caller's panic rule). Blocks for the open.
    ///
    /// # Errors
    ///
    /// When the file cannot be opened or migrated, its schema is newer than this build's, or the
    /// thread cannot start: the history is then unavailable.
    pub fn open(path: &Path, run: fn(Box<dyn FnOnce() + Send>)) -> Result<Self, HistoryError> {
        let conn = schema::open_writer(path)?;
        let (sender, receiver) = std::sync::mpsc::channel();
        let history = Self(Arc::new(Inner {
            path: path.to_owned(),
            sender,
            pending: Mutex::new(0),
            handled: Condvar::new(),
            ended: AtomicBool::new(false),
        }));
        let feed = writer::Feed::new(receiver, Arc::downgrade(&history.0));
        std::thread::Builder::new()
            .name("vre-bridge-history".to_owned())
            .spawn(move || run(Box::new(move || writer::run(conn, &feed))))
            .map_err(HistoryError::Thread)?;
        Ok(history)
    }

    fn send(&self, write: Write) {
        *self.pending() += 1;
        if self.0.sender.send(write).is_err() {
            let mut pending = self.pending();
            *pending = pending.saturating_sub(1);
            self.0.handled.notify_all();
            drop(pending);
            if !self.0.ended.swap(true, Ordering::Relaxed) {
                tracing::error!("the history's writer thread has ended; this and later entries are dropped");
            }
        }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, u64> {
        self.0.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Appends `event`; a row with an `event_key` stays open until [`end`](Self::end).
    pub fn append(&self, event: Event) {
        self.send(Write::Insert(event));
    }

    /// Closes the open row `key`; a closed or unknown one is left as it is.
    pub fn end(&self, key: &EventKey, end: End) {
        self.send(Write::End(key.clone(), end));
    }

    pub fn set_left_out(&self, left_out: LeftOut) {
        self.send(Write::SetLeftOut(left_out));
    }

    pub fn forget_left_out(&self, project: &str) {
        self.send(Write::ForgetLeftOut(project.to_owned()));
    }

    /// Deletes the events that began more than [`RETENTION`] before `now`.
    pub fn prune(&self, now: DateTime<Utc>) {
        self.send(Write::Prune(now));
    }

    /// Closes the open page refreshes and nightly runs that began before `started_before`, with
    /// outcome `interrupted` and reason `restart`: their process ended before they did.
    pub fn close_interrupted(&self, started_before: DateTime<Utc>) {
        self.send(Write::CloseInterrupted(started_before));
    }

    /// Blocks until every entry sent so far is written or dropped, for at most `bound`; whether it
    /// was.
    pub fn flush(&self, bound: Duration) -> bool {
        let deadline = Instant::now() + bound;
        let mut pending = self.pending();
        while *pending > 0 {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            pending = self
                .0
                .handled
                .wait_timeout(pending, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    /// The latest `limit` events within [`RETENTION`] before `now`, newest first. Blocks.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn recent(&self, now: DateTime<Utc>, limit: u32) -> Result<Vec<Event>, HistoryError> {
        self.page(now, None, 0, limit)
    }

    /// Up to `limit` events within [`RETENTION`] before `now` past the newest `offset`, newest
    /// first (ties in the order written), only `project`'s when one is given. A row
    /// [`prune`](Self::prune) has not yet deleted is left out all the same. Blocks.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn page(
        &self,
        now: DateTime<Utc>,
        project: Option<&str>,
        offset: u64,
        limit: u32,
    ) -> Result<Vec<Event>, HistoryError> {
        let conn = schema::open_reader(&self.0.path)?;
        let mut stmt = conn.prepare(
            "SELECT event_key, at, ended_at, kind, \"trigger\", project, server, outcome, reason, duration_ms, \
             dump_bytes, unpacked_bytes, snapshot_bytes, media_bytes, account_id, detail \
             FROM events WHERE at >= ?4 AND (?1 IS NULL OR project = ?1) \
             ORDER BY at DESC, id DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt.query_map(params![project, limit, signed(offset), stored(cutoff(now))], raw_event)?;
        rows.map(|row| row?.event()).collect()
    }

    /// Every project a row within [`RETENTION`] before `now` names, sorted. Blocks.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn projects(&self, now: DateTime<Utc>) -> Result<Vec<String>, HistoryError> {
        let conn = schema::open_reader(&self.0.path)?;
        let mut stmt = conn
            .prepare("SELECT DISTINCT project FROM events WHERE project IS NOT NULL AND at >= ?1 ORDER BY project")?;
        let rows = stmt.query_map([stored(cutoff(now))], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Each project's last check by the history: the end of its latest refresh that ended
    /// `refreshed` or `unchanged`. Blocks.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn last_checks(&self) -> Result<Vec<(String, DateTime<Utc>)>, HistoryError> {
        let conn = schema::open_reader(&self.0.path)?;
        let mut stmt = conn.prepare(
            "SELECT project, max(ended_at) FROM events \
             WHERE kind = 'refresh' AND outcome IN ('refreshed', 'unchanged') \
               AND project IS NOT NULL AND ended_at IS NOT NULL \
             GROUP BY project ORDER BY project",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        rows.map(|row| {
            let (project, at) = row?;
            Ok((project, parsed(&at)?))
        })
        .collect()
    }

    /// Each project's latest ended refresh: the outcome its status line showed when the process
    /// that wrote it ended. Blocks.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn last_outcomes(&self) -> Result<Vec<LastOutcome>, HistoryError> {
        let conn = schema::open_reader(&self.0.path)?;
        let mut stmt = conn.prepare(
            "SELECT project, outcome, reason FROM events AS e \
             WHERE kind = 'refresh' AND project IS NOT NULL AND ended_at IS NOT NULL \
               AND id = (SELECT id FROM events AS f \
                         WHERE f.kind = 'refresh' AND f.project = e.project AND f.ended_at IS NOT NULL \
                         ORDER BY f.ended_at DESC, f.id DESC LIMIT 1) \
             ORDER BY project",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(LastOutcome {
                project: row.get(0)?,
                outcome: row.get(1)?,
                reason: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn left_out(&self) -> Result<Vec<LeftOut>, HistoryError> {
        let conn = schema::open_reader(&self.0.path)?;
        let mut stmt =
            conn.prepare("SELECT project, generation, resource_count, value_count FROM left_out ORDER BY project")?;
        let rows = stmt.query_map([], |row| {
            Ok(LeftOut {
                project: row.get(0)?,
                generation: row.get(1)?,
                resources: unsigned(row.get(2)?),
                values: unsigned(row.get(3)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The row `key`, open or closed. Blocks.
    ///
    /// # Errors
    ///
    /// When the file cannot be read.
    pub fn by_key(&self, key: &EventKey) -> Result<Option<Event>, HistoryError> {
        let conn = schema::open_reader(&self.0.path)?;
        conn.query_row(
            "SELECT event_key, at, ended_at, kind, \"trigger\", project, server, outcome, reason, duration_ms, \
             dump_bytes, unpacked_bytes, snapshot_bytes, media_bytes, account_id, detail \
             FROM events WHERE event_key = ?1",
            [key.as_str()],
            raw_event,
        )
        .optional()?
        .map(RawEvent::event)
        .transpose()
    }
}

/// A row as SQLite returns it, before its words are checked.
struct RawEvent {
    event_key: Option<String>,
    at: String,
    ended_at: Option<String>,
    kind: String,
    trigger: Option<String>,
    project: Option<String>,
    server: Option<String>,
    outcome: Option<String>,
    reason: Option<String>,
    duration_ms: Option<i64>,
    sizes: [Option<i64>; 4],
    account_id: Option<String>,
    detail: Option<String>,
}

fn raw_event(row: &Row<'_>) -> rusqlite::Result<RawEvent> {
    Ok(RawEvent {
        event_key: row.get(0)?,
        at: row.get(1)?,
        ended_at: row.get(2)?,
        kind: row.get(3)?,
        trigger: row.get(4)?,
        project: row.get(5)?,
        server: row.get(6)?,
        outcome: row.get(7)?,
        reason: row.get(8)?,
        duration_ms: row.get(9)?,
        sizes: [row.get(10)?, row.get(11)?, row.get(12)?, row.get(13)?],
        account_id: row.get(14)?,
        detail: row.get(15)?,
    })
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

impl RawEvent {
    fn event(self) -> Result<Event, HistoryError> {
        let kind = Kind::parse(&self.kind).ok_or_else(|| HistoryError::Unknown(format!("a kind {:?}", self.kind)))?;
        let trigger = self
            .trigger
            .map(|t| Trigger::parse(&t).ok_or_else(|| HistoryError::Unknown(format!("a trigger {t:?}"))))
            .transpose()?;
        let sizes = match self.sizes {
            [Some(dump), Some(unpacked), Some(snapshot), Some(media)] => Some(EventSizes {
                dump: unsigned(dump),
                unpacked: unsigned(unpacked),
                snapshot: unsigned(snapshot),
                media: unsigned(media),
            }),
            _ => None,
        };
        Ok(Event {
            event_key: self.event_key.map(EventKey),
            at: parsed(&self.at)?,
            ended_at: self.ended_at.as_deref().map(parsed).transpose()?,
            kind,
            trigger,
            project: self.project,
            server: self.server,
            outcome: self.outcome,
            reason: self.reason,
            duration_ms: self.duration_ms.map(unsigned),
            sizes,
            account_id: self.account_id,
            detail: self.detail,
        })
    }
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn insert(tx: &rusqlite::Transaction<'_>, event: &Event) -> rusqlite::Result<usize> {
    let sizes = event.sizes.map(|s| [s.dump, s.unpacked, s.snapshot, s.media].map(signed));
    tx.execute(
        "INSERT INTO events (event_key, at, ended_at, kind, \"trigger\", project, server, outcome, reason, \
         duration_ms, dump_bytes, unpacked_bytes, snapshot_bytes, media_bytes, account_id, detail) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            event.event_key.as_ref().map(EventKey::as_str),
            stored(event.at),
            event.ended_at.map(stored),
            event.kind.as_str(),
            event.trigger.map(Trigger::as_str),
            event.project,
            event.server,
            event.outcome,
            event.reason,
            event.duration_ms.map(signed),
            sizes.map(|s| s[0]),
            sizes.map(|s| s[1]),
            sizes.map(|s| s[2]),
            sizes.map(|s| s[3]),
            event.account_id,
            event.detail,
        ],
    )
}

fn end(tx: &rusqlite::Transaction<'_>, key: &EventKey, end: &End) -> rusqlite::Result<usize> {
    let sizes = end.sizes.map(|s| [s.dump, s.unpacked, s.snapshot, s.media].map(signed));
    tx.execute(
        "UPDATE events SET ended_at = ?2, outcome = ?3, reason = ?4, duration_ms = ?5, dump_bytes = ?6, \
         unpacked_bytes = ?7, snapshot_bytes = ?8, media_bytes = ?9 \
         WHERE event_key = ?1 AND ended_at IS NULL",
        params![
            key.as_str(),
            stored(end.ended_at),
            end.outcome,
            end.reason,
            end.duration_ms.map(signed),
            sizes.map(|s| s[0]),
            sizes.map(|s| s[1]),
            sizes.map(|s| s[2]),
            sizes.map(|s| s[3]),
        ],
    )
}

fn set_left_out(tx: &rusqlite::Transaction<'_>, left_out: &LeftOut) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO left_out (project, generation, resource_count, value_count) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (project) DO UPDATE SET generation = excluded.generation, \
         resource_count = excluded.resource_count, value_count = excluded.value_count",
        params![
            left_out.project,
            left_out.generation,
            signed(left_out.resources),
            signed(left_out.values)
        ],
    )
}

fn forget_left_out(tx: &rusqlite::Transaction<'_>, project: &str) -> rusqlite::Result<usize> {
    tx.execute("DELETE FROM left_out WHERE project = ?1", [project])
}

/// The start of the retention that ends at `now`: a row that began before it is past it.
fn cutoff(now: DateTime<Utc>) -> DateTime<Utc> {
    now.checked_sub_signed(RETENTION).unwrap_or(DateTime::<Utc>::MIN_UTC)
}

fn prune(tx: &rusqlite::Transaction<'_>, now: DateTime<Utc>) -> rusqlite::Result<usize> {
    tx.execute("DELETE FROM events WHERE at < ?1", [stored(cutoff(now))])
}

fn close_interrupted(tx: &rusqlite::Transaction<'_>, started_before: DateTime<Utc>) -> rusqlite::Result<usize> {
    tx.execute(
        "UPDATE events SET ended_at = ?1, outcome = 'interrupted', reason = 'restart' \
         WHERE ended_at IS NULL AND at < ?1 \
           AND ((kind = 'refresh' AND \"trigger\" = 'page') OR kind = 'nightly_run')",
        [stored(started_before)],
    )
}

#[cfg(test)]
mod tests;
