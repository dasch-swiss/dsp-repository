use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

use crate::{Generation, LazyPoll, Provenance, ReadyToken, ReadyTokenPoll};

const INTERVAL: Duration = Duration::from_millis(50);
/// Long enough for several rounds, so a missing announcement is not just a late one.
const QUIET: Duration = Duration::from_millis(400);
const WITHIN: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Recording(Mutex<Vec<String>>);

impl Recording {
    fn announced(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// Waits until `count` announcements arrived, or [`WITHIN`] passed.
    fn wait_for(&self, count: usize) -> Vec<String> {
        let deadline = Instant::now() + WITHIN;
        while self.announced().len() < count && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        self.announced()
    }

    /// A callback that records each shortcode it is called with.
    fn callback(self: &Arc<Self>) -> Arc<dyn Fn(&str) + Send + Sync> {
        let recording = Arc::clone(self);
        Arc::new(move |shortcode| recording.0.lock().unwrap().push(shortcode.to_string()))
    }
}

fn token_bytes(generation: &str) -> Vec<u8> {
    ReadyToken {
        provenance: Provenance {
            generation: Generation::parse(generation).expect("a generation name"),
            as_of: "2026-11-20T01:02:03Z".to_string(),
            server: "prod".to_string(),
            interim_format_version: 1,
            transformation_version: 1,
            inputs_digest: format!("sha256:{}", "0".repeat(64)),
        },
        previous_generation: None,
    }
    .to_bytes()
}

/// Writes the token in `dir` as the bridge does, by a rename, so no round sees half a token.
fn write_token(dir: &Path, bytes: &[u8]) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(".ready.tmp"), bytes).unwrap();
    fs::rename(dir.join(".ready.tmp"), dir.join(".ready")).unwrap();
}

const FIRST: &str = "20261120T010203Z-9f3a1c2e";
const SECOND: &str = "20261121T010203Z-0b1d2e3f";

fn started(root: &Path) -> (ReadyTokenPoll, Arc<Recording>) {
    let recording = Arc::new(Recording::default());
    let poll = ReadyTokenPoll::start("test-ready-token-poll", root.to_path_buf(), INTERVAL, recording.callback());
    (poll, recording)
}

#[test]
fn test_start_tokens_present_before_are_not_announced() {
    let dir = tempfile::tempdir().unwrap();
    write_token(&dir.path().join("0803"), &token_bytes(FIRST));

    let (_poll, recording) = started(dir.path());
    thread::sleep(QUIET);

    assert!(recording.announced().is_empty(), "{:?}", recording.announced());
}

#[test]
fn test_start_token_written_after_is_announced() {
    let dir = tempfile::tempdir().unwrap();
    let (_poll, recording) = started(dir.path());

    write_token(&dir.path().join("0803"), &token_bytes(FIRST));

    assert_eq!(recording.wait_for(1), ["0803"]);
}

#[test]
fn test_start_token_rewritten_with_other_bytes_is_announced_again() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("0803");
    write_token(&project, &token_bytes(FIRST));
    let (_poll, recording) = started(dir.path());

    write_token(&project, &token_bytes(SECOND));
    assert_eq!(recording.wait_for(1), ["0803"]);
    write_token(&project, &token_bytes(FIRST));

    assert_eq!(recording.wait_for(2), ["0803", "0803"]);
}

#[test]
fn test_start_token_rewritten_with_identical_bytes_is_not_announced() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("0803");
    write_token(&project, &token_bytes(FIRST));
    let (_poll, recording) = started(dir.path());

    write_token(&project, &token_bytes(FIRST));
    thread::sleep(QUIET);

    assert!(recording.announced().is_empty(), "{:?}", recording.announced());
}

#[test]
fn test_start_token_removed_is_announced() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("0803");
    write_token(&project, &token_bytes(FIRST));
    let (_poll, recording) = started(dir.path());

    fs::remove_file(project.join(".ready")).unwrap();

    assert_eq!(recording.wait_for(1), ["0803"]);
}

#[test]
fn test_start_token_replaced_by_an_invalid_one_is_announced() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("0803");
    write_token(&project, &token_bytes(FIRST));
    let (_poll, recording) = started(dir.path());

    write_token(&project, b"{}\n");

    assert_eq!(recording.wait_for(1), ["0803"]);
}

#[test]
fn test_start_token_of_a_non_shortcode_directory_is_never_announced() {
    let dir = tempfile::tempdir().unwrap();
    let (_poll, recording) = started(dir.path());

    for name in ["lost+found", "083c", "PROVENANCE"] {
        write_token(&dir.path().join(name), &token_bytes(FIRST));
    }
    write_token(&dir.path().join("0803"), &token_bytes(FIRST));

    // The shortcode's announcement shows a round ran after every token was written.
    assert_eq!(recording.wait_for(1), ["0803"]);
    thread::sleep(QUIET);
    assert_eq!(recording.announced(), ["0803"]);
}

#[test]
fn test_add_every_callback_is_called() {
    let dir = tempfile::tempdir().unwrap();
    let (poll, first) = started(dir.path());
    let second = Arc::new(Recording::default());
    poll.add(second.callback());

    write_token(&dir.path().join("0803"), &token_bytes(FIRST));

    assert_eq!(first.wait_for(1), ["0803"]);
    assert_eq!(second.wait_for(1), ["0803"]);
}

#[test]
fn test_lazy_poll_first_subscribe_starts_from_a_baseline_and_a_later_one_is_added() {
    let dir = tempfile::tempdir().unwrap();
    write_token(&dir.path().join("0803"), &token_bytes(FIRST));
    let poll = LazyPoll::new("test-ready-token-poll", dir.path()).with_interval(INTERVAL);
    let (first, second) = (Arc::new(Recording::default()), Arc::new(Recording::default()));
    poll.subscribe(first.callback());
    poll.subscribe(second.callback());

    write_token(&dir.path().join("0804"), &token_bytes(FIRST));

    assert_eq!(first.wait_for(1), ["0804"]);
    assert_eq!(second.wait_for(1), ["0804"]);
    thread::sleep(QUIET);
    assert_eq!(first.announced(), ["0804"], "one poll announces each change once");
}

#[test]
fn test_add_panicking_callback_leaves_the_others_called_and_the_poll_running() {
    let dir = tempfile::tempdir().unwrap();
    let poll = ReadyTokenPoll::start(
        "test-ready-token-poll",
        dir.path().to_path_buf(),
        INTERVAL,
        Arc::new(|_: &str| panic!("a callback's own fault")),
    );
    let recording = Arc::new(Recording::default());
    poll.add(recording.callback());

    write_token(&dir.path().join("0803"), &token_bytes(FIRST));
    assert_eq!(recording.wait_for(1), ["0803"]);
    write_token(&dir.path().join("0804"), &token_bytes(FIRST));

    assert_eq!(recording.wait_for(2), ["0803", "0804"]);
}

#[test]
fn test_start_thread_takes_the_name_given() {
    let dir = tempfile::tempdir().unwrap();
    let names = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&names);
    let _poll = ReadyTokenPoll::start(
        "media-ready-token-poll",
        dir.path().to_path_buf(),
        INTERVAL,
        Arc::new(move |_: &str| recorded.lock().unwrap().push(thread::current().name().map(str::to_string))),
    );

    write_token(&dir.path().join("0803"), &token_bytes(FIRST));

    let deadline = Instant::now() + WITHIN;
    while names.lock().unwrap().is_empty() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*names.lock().unwrap(), [Some("media-ready-token-poll".to_string())]);
}

#[test]
fn test_drop_on_the_poll_thread_from_a_callback_returns() {
    let dir = tempfile::tempdir().unwrap();
    let held: Arc<Mutex<Option<ReadyTokenPoll>>> = Arc::new(Mutex::new(None));
    let dropped = Arc::new(Mutex::new(false));
    let (holder, flag) = (Arc::clone(&held), Arc::clone(&dropped));
    let poll = ReadyTokenPoll::start(
        "test-ready-token-poll",
        dir.path().to_path_buf(),
        INTERVAL,
        Arc::new(move |_: &str| {
            drop(holder.lock().unwrap().take());
            *flag.lock().unwrap() = true;
        }),
    );
    *held.lock().unwrap() = Some(poll);

    write_token(&dir.path().join("0803"), &token_bytes(FIRST));

    let deadline = Instant::now() + WITHIN;
    while !*dropped.lock().unwrap() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(*dropped.lock().unwrap(), "the drop on the poll thread did not return");
}

#[test]
fn test_drop_stops_the_poll_thread() {
    let dir = tempfile::tempdir().unwrap();
    let (poll, recording) = started(dir.path());

    drop(poll);

    // The thread held the only other reference to the recording; `drop` returned after joining it.
    assert_eq!(Arc::strong_count(&recording), 1);
    write_token(&dir.path().join("0803"), &token_bytes(FIRST));
    thread::sleep(QUIET);
    assert!(recording.announced().is_empty(), "{:?}", recording.announced());
}
