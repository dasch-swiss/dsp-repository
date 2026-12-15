//! The Ready-token poll of one subtree: every interval, the token of each known project, and of
//! each project known the round before, is read and compared with what the last round saw, and each
//! project whose token appeared, changed or went is announced. A poll, not a file-system watch: the
//! subtree may be NFS.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::{known_projects, read_token, InvalidToken, ReadyToken, TokenError};

type Callbacks = Arc<Mutex<Vec<Arc<dyn Fn(&str) + Send + Sync>>>>;

/// The shortest interval the poll takes, so it never spins on a subtree that may be NFS.
const MIN_INTERVAL: Duration = Duration::from_millis(10);

/// How often a reader polls its subtree's tokens unless its host says otherwise.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(30);

/// A [`ReadyTokenPoll`] over one subtree that the first subscriber starts and each later one is
/// added to: what a reader's `subscribe` runs. Dropping it stops the poll, as dropping the poll
/// does.
pub struct LazyPoll {
    thread_name: &'static str,
    root: PathBuf,
    interval: Duration,
    running: Mutex<Option<ReadyTokenPoll>>,
}

impl LazyPoll {
    /// A poll of the subtree at `root` on the thread `thread_name`, every
    /// [`DEFAULT_POLL_INTERVAL`]; nothing runs before the first [`LazyPoll::subscribe`].
    pub fn new(thread_name: &'static str, root: impl Into<PathBuf>) -> Self {
        Self {
            thread_name,
            root: root.into(),
            interval: DEFAULT_POLL_INTERVAL,
            running: Mutex::new(None),
        }
    }

    /// Poll every `interval` instead; the poll takes no less than 10 ms.
    #[must_use]
    pub fn with_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    /// The first call starts the poll with `callback`, reading every token before it returns, as
    /// [`ReadyTokenPoll::start`] does; a later call adds `callback` to the running poll.
    pub fn subscribe(&self, callback: Arc<dyn Fn(&str) + Send + Sync>) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        match running.as_ref() {
            Some(poll) => poll.add(callback),
            None => {
                *running = Some(ReadyTokenPoll::start(
                    self.thread_name,
                    self.root.clone(),
                    self.interval,
                    callback,
                ))
            }
        }
    }
}

/// The poll thread over one subtree. Dropping it stops the thread and waits for it to end.
pub struct ReadyTokenPoll {
    callbacks: Callbacks,
    /// Dropped to stop the thread: its `recv_timeout` then returns at once.
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl ReadyTokenPoll {
    /// Reads every token below `root` as the baseline, announcing nothing for it, then starts the
    /// thread `thread_name` that polls every `interval`, but no more often than every 10 ms, and
    /// calls `callback` with each change from then on. A callback is called on that thread, so it
    /// hands off and returns.
    #[must_use]
    pub fn start(
        thread_name: &str,
        root: PathBuf,
        interval: Duration,
        callback: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> Self {
        let interval = interval.max(MIN_INTERVAL);
        let callbacks: Callbacks = Arc::new(Mutex::new(vec![callback]));
        let mut tokens = Tokens::new(root);
        tokens.round();
        let (stop, stopped) = mpsc::channel::<()>();
        let polled = Arc::clone(&callbacks);
        let spawned = thread::Builder::new().name(thread_name.to_string()).spawn(move || {
            // `Disconnected`, the stop, ends the loop; nothing is ever sent.
            while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(interval) {
                let Ok(changed) = catch_unwind(AssertUnwindSafe(|| tokens.round())) else {
                    tracing::error!("a round of the Ready-token poll panicked; the next one runs as usual");
                    continue;
                };
                for shortcode in changed {
                    announce(&polled, &shortcode);
                }
            }
        });
        let thread = match spawned {
            Ok(thread) => Some(thread),
            Err(error) => {
                tracing::error!(%error, "the Ready-token poll cannot start: no changed project is announced");
                None
            }
        };
        Self { callbacks, stop: Some(stop), thread }
    }

    /// Calls `callback` too, from the next change on.
    pub fn add(&self, callback: Arc<dyn Fn(&str) + Send + Sync>) {
        self.callbacks.lock().unwrap_or_else(PoisonError::into_inner).push(callback);
    }
}

impl Drop for ReadyTokenPoll {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            // A callback that held the last handle on the poll drops it on the poll thread, which
            // cannot join itself; it ends on its own once the stop is seen.
            if thread.thread().id() == thread::current().id() {
                return;
            }
            if thread.join().is_err() {
                tracing::error!("the Ready-token poll panicked");
            }
        }
    }
}

/// A callback that panics is logged and skipped, so the poll goes on for the others. The callbacks
/// are called outside the lock, so one may `add` another.
fn announce(callbacks: &Callbacks, shortcode: &str) {
    let callbacks = callbacks.lock().unwrap_or_else(PoisonError::into_inner).clone();
    for callback in callbacks {
        if catch_unwind(AssertUnwindSafe(|| callback(shortcode))).is_err() {
            tracing::error!(shortcode, "a poll callback panicked");
        }
    }
}

/// What the poll last saw of each project's token.
struct Tokens {
    root: PathBuf,
    seen: BTreeMap<String, Seen>,
    /// Projects whose token could not be read in the last round they were polled; logged once
    /// on failing and once on recovering, not every round.
    failing: BTreeSet<String>,
    root_failing: bool,
}

/// A token, compared by its content: two tokens are equal exactly when their canonical encodings
/// are.
#[derive(PartialEq)]
enum Seen {
    Token(ReadyToken),
    /// A token that does not parse is still a change: its reader answers `Unavailable`.
    Invalid(InvalidToken),
}

impl Tokens {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            seen: BTreeMap::new(),
            failing: BTreeSet::new(),
            root_failing: false,
        }
    }

    /// The shortcodes whose token appeared, changed or went since the last round. A project whose
    /// token cannot be read is skipped and keeps what the last round saw of it; while the root
    /// cannot be listed, the round announces nothing, and a baseline taken then is empty, so the
    /// first round that lists the root announces every project it finds. `seen` changes only once
    /// the round has read every token, so a round that panics announces its changes the next time.
    fn round(&mut self) -> Vec<String> {
        let listed = match known_projects(&self.root) {
            Ok(listed) => listed,
            Err(error) => {
                if !self.root_failing {
                    tracing::warn!(%error, root = %self.root.display(), "the Ready-token poll cannot list the subtree");
                }
                self.root_failing = true;
                return Vec::new();
            }
        };
        if std::mem::take(&mut self.root_failing) {
            tracing::info!(root = %self.root.display(), "the Ready-token poll lists the subtree again");
        }
        let polled: BTreeSet<String> = listed.into_iter().chain(self.seen.keys().cloned()).collect();
        let mut changed = Vec::new();
        for shortcode in polled {
            let now = match read_token(&self.root, &shortcode) {
                Ok(token) => token.map(Seen::Token),
                Err(TokenError::Invalid(invalid)) => Some(Seen::Invalid(invalid)),
                Err(TokenError::Unreadable(kind)) => {
                    if self.failing.insert(shortcode.clone()) {
                        tracing::warn!(shortcode, ?kind, "the Ready-token poll cannot read the project's token");
                    }
                    continue;
                }
            };
            if self.failing.remove(&shortcode) {
                tracing::info!(shortcode, "the Ready-token poll reads the project's token again");
            }
            if self.seen.get(&shortcode) != now.as_ref() {
                changed.push((shortcode, now));
            }
        }
        let mut announced = Vec::with_capacity(changed.len());
        for (shortcode, now) in changed {
            match now {
                Some(now) => self.seen.insert(shortcode.clone(), now),
                None => self.seen.remove(&shortcode),
            };
            announced.push(shortcode);
        }
        announced
    }
}
