use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

use cpe_ports::{ArchiveProjection, ChangeListener};
use shared_stand_in::{Generation, Provenance, ReadyToken};

use crate::LiveArchiveProjection;

#[derive(Default)]
struct Recording(Mutex<Vec<String>>);

impl ChangeListener for Recording {
    fn changed(&self, shortcode: &str) {
        self.0.lock().unwrap().push(shortcode.to_string());
    }
}

fn token_bytes() -> Vec<u8> {
    ReadyToken {
        provenance: Provenance {
            generation: Generation::parse("20261120T010203Z-9f3a1c2e").expect("a generation name"),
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

/// Catches the adapter no longer forwarding the poll's announcements to its listeners, the first
/// and a later one; the poll's own behaviour is tested in `shared-stand-in`.
#[test]
fn test_subscribe_token_written_after_is_announced_to_every_listener() {
    let dir = tempfile::tempdir().unwrap();
    let adapter = LiveArchiveProjection::new(dir.path()).with_poll_interval(Duration::from_millis(50));
    let (first, second) = (Arc::new(Recording::default()), Arc::new(Recording::default()));
    adapter.subscribe(first.clone());
    adapter.subscribe(second.clone());

    // Written by a rename, as the bridge does, so no round sees half a token.
    let project = dir.path().join("0803");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join(".ready.tmp"), token_bytes()).unwrap();
    fs::rename(project.join(".ready.tmp"), project.join(".ready")).unwrap();

    let deadline = Instant::now() + Duration::from_secs(2);
    let told = || !first.0.lock().unwrap().is_empty() && !second.0.lock().unwrap().is_empty();
    while !told() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*first.0.lock().unwrap(), ["0803"]);
    assert_eq!(*second.0.lock().unwrap(), ["0803"]);
}
