use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use shared_stand_in::TOKEN_FILE;

use crate::test_support::{commit, place, subtrees, token, token_with, GEN_A, GEN_B, SC};
use crate::{Online, OnlineSizes, Subtree};

/// The bytes of the regular files below `dir`, counted independently of the code under test.
fn bytes_below(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .expect("list")
        .map(|entry| entry.expect("entry").path())
        .map(|path| {
            if path.is_dir() {
                bytes_below(&path)
            } else {
                fs::metadata(&path).expect("stat").len()
            }
        })
        .sum()
}

#[test]
fn test_online_reports_the_sync_tokens_time_and_the_current_generations_sizes() {
    let (_dir, subtrees) = subtrees();
    commit(&subtrees, SC, &token(GEN_A, None));
    commit(&subtrees, SC, &token(GEN_B, Some(GEN_A)));
    // A file nested below the media generation counts too.
    let nested = subtrees.root(Subtree::Media).join(SC).join(GEN_B).join("files");
    fs::create_dir(&nested).expect("create a nested directory");
    fs::write(nested.join("a.xml"), [0u8; 1_000]).expect("write a nested file");

    let online = subtrees.online(SC).expect("the project is online");

    let sync = subtrees.root(Subtree::Sync).join(SC);
    let media = subtrees.root(Subtree::Media).join(SC);
    let token_time = fs::metadata(sync.join(TOKEN_FILE)).expect("stat").modified().expect("mtime");
    let sizes = OnlineSizes {
        sync: bytes_below(&sync.join(GEN_B)),
        media: bytes_below(&media.join(GEN_B)),
    };
    assert_eq!(online, Online { written_at: token_time, sizes: Some(sizes) });
    // The previous generation, kept on disk, is not online.
    assert!(sizes.media >= 1_000);
    assert!(sizes.sync < bytes_below(&sync), "{online:?}");
}

#[test]
fn test_online_without_sizes_when_the_generation_cannot_be_measured() {
    let (_dir, subtrees) = subtrees();
    commit(&subtrees, SC, &token(GEN_A, None));
    let locked = subtrees.root(Subtree::Media).join(SC).join(GEN_A).join("locked");
    fs::create_dir(&locked).expect("create a nested directory");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("lock it");
    if fs::read_dir(&locked).is_ok() {
        // Root reads it anyway: nothing to test.
        return;
    }

    let online = subtrees.online(SC);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("unlock it for cleanup");

    let online = online.expect("the tokens alone decide that the project is online");
    assert_eq!(online.sizes, None);
}

#[test]
fn test_online_none_without_a_valid_token_in_both_subtrees() {
    let (_dir, subtrees) = subtrees();
    assert_eq!(subtrees.online(SC), None, "no token at all");

    place(subtrees.root(Subtree::Media), SC, &token(GEN_A, None));
    assert_eq!(subtrees.online(SC), None, "a media token alone");

    let (_dir, subtrees) = crate::test_support::subtrees();
    commit(&subtrees, SC, &token(GEN_A, None));
    fs::write(subtrees.root(Subtree::Sync).join(SC).join(TOKEN_FILE), b"not a token").expect("break the token");
    assert_eq!(subtrees.online(SC), None, "a broken sync token");

    let (_dir, subtrees) = crate::test_support::subtrees();
    commit(&subtrees, SC, &token(GEN_A, None));
    fs::remove_dir_all(subtrees.root(Subtree::Media).join(SC).join(GEN_A)).expect("remove the generation");
    assert_eq!(subtrees.online(SC), None, "a media token naming a missing generation");
}

#[test]
fn test_online_none_when_the_tokens_name_different_generations() {
    let (_dir, subtrees) = subtrees();
    commit(&subtrees, SC, &token(GEN_A, None));
    // A refresh that replaced the media token and died before the sync token: recovery's case.
    let media = subtrees.root(Subtree::Media);
    place(media, SC, &token_with(GEN_B, Some(GEN_A), "prod"));

    assert_eq!(subtrees.online(SC), None);
}
