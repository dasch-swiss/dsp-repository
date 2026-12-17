//! The deletion of expired replaced generations between refreshes.

use std::sync::Arc;

use vre_bridge_store::Lock;

use crate::clock::FakeClock;
use crate::expiry::Expiry;
use crate::test_support::{Dirs, FakeVre, Recording};
use crate::VreBridge;

const NOW: &str = "2026-11-20T12:00:00Z";
const CURRENT: &str = "20261120T110000Z-0000000c";
/// Replaced an hour and a second before [`NOW`].
const EXPIRED: &str = "20261119T010000Z-0000000a";
/// Replaced ten minutes before [`NOW`].
const RECENT: &str = "20261118T010000Z-0000000b";

/// 0803 online at [`CURRENT`], with [`EXPIRED`] and [`RECENT`] replaced in both subtrees; a
/// bridge whose clock reads [`NOW`].
fn replaced(dirs: &Dirs) -> VreBridge {
    dirs.seed(dirs.sync.path(), "0803", CURRENT);
    dirs.seed(dirs.media.path(), "0803", CURRENT);
    let record = format!("{EXPIRED} 2026-11-20T10:59:59Z\n{RECENT} 2026-11-20T11:50:00Z\n");
    for root in [dirs.sync.path(), dirs.media.path()] {
        for generation in [EXPIRED, RECENT] {
            std::fs::create_dir_all(root.join("0803").join(generation)).unwrap();
        }
        std::fs::write(root.join("0803").join(".replaced"), &record).unwrap();
    }
    let clock = Arc::new(FakeClock::at(NOW));
    let vre = Arc::new(FakeVre::new(Arc::clone(&clock)));
    dirs.bridge(dirs.settings("0803=prod"), vre, Arc::new(Recording::default()), clock)
}

#[tokio::test]
async fn test_a_pass_deletes_the_generations_replaced_more_than_an_hour_ago() {
    let dirs = Dirs::new();
    let bridge = replaced(&dirs);

    let expiry = bridge.active().expire_replaced().await;

    assert_eq!(expiry, Expiry::Done { deleted: 2 });
    for root in [dirs.sync.path(), dirs.media.path()] {
        let project = root.join("0803");
        assert!(!project.join(EXPIRED).exists(), "{}", project.display());
        assert!(project.join(RECENT).is_dir(), "{}", project.display());
        assert!(project.join(CURRENT).is_dir(), "{}", project.display());
    }
}

#[tokio::test]
async fn test_a_pass_while_the_lock_is_held_deletes_nothing() {
    let dirs = Dirs::new();
    let bridge = replaced(&dirs);
    let held = Lock::try_acquire(&dirs.lock_file()).unwrap().unwrap();

    let expiry = bridge.active().expire_replaced().await;

    assert_eq!(expiry, Expiry::LockHeld);
    for root in [dirs.sync.path(), dirs.media.path()] {
        assert!(root.join("0803").join(EXPIRED).is_dir(), "{}", root.display());
    }
    drop(held);
}
