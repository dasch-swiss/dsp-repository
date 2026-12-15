use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use chrono::{DateTime, TimeDelta, Utc};
use shared_stand_in::{Generation, Provenance, ReadyToken, TOKEN_FILE};
use tempfile::TempDir;

use crate::{Subtree, Subtrees};

pub const SC: &str = "0803";

pub const GEN_A: &str = "20261118T010203Z-0000000a";
pub const GEN_B: &str = "20261119T010203Z-0000000b";
pub const GEN_C: &str = "20261120T010203Z-0000000c";

pub fn generation(name: &str) -> Generation {
    Generation::parse(name).expect("a well-formed generation")
}

/// A token for `current` that replaced `previous`; `server` tells two provenances apart.
pub fn token_with(current: &str, previous: Option<&str>, server: &str) -> ReadyToken {
    ReadyToken {
        provenance: Provenance {
            generation: generation(current),
            as_of: "2026-11-20T01:02:03.456Z".to_owned(),
            server: server.to_owned(),
            interim_format_version: 1,
            transformation_version: 1,
            inputs_digest: format!("sha256:{}", "0".repeat(64)),
        },
        previous_generation: previous.map(generation),
    }
}

pub fn token(current: &str, previous: Option<&str>) -> ReadyToken {
    token_with(current, previous, "prod")
}

/// Two empty subtree roots, `sync` and `media`, in a temporary directory.
pub fn subtrees() -> (TempDir, Subtrees) {
    let dir = TempDir::new().expect("a temporary directory");
    let sync = dir.path().join("sync");
    let media = dir.path().join("media");
    fs::create_dir(&sync).expect("create sync");
    fs::create_dir(&media).expect("create media");
    (dir, Subtrees::new(sync, media))
}

/// `minutes` after a fixed instant, the tests' clock.
pub fn at(minutes: i64) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-11-20T01:00:00Z")
        .expect("an instant")
        .with_timezone(&Utc)
        + TimeDelta::minutes(minutes)
}

/// Writes a generation with a snapshot and the rights record and commits `token` for it at
/// [`at(0)`](at).
pub fn commit(subtrees: &Subtrees, shortcode: &str, token: &ReadyToken) {
    commit_at(subtrees, shortcode, token, at(0));
}

/// As [`commit`], with the commit's instant `now`.
pub fn commit_at(subtrees: &Subtrees, shortcode: &str, token: &ReadyToken, now: DateTime<Utc>) {
    let mut writer = subtrees.begin(shortcode, token.provenance.generation.clone()).expect("begin");
    writer
        .write(Subtree::Sync, "snapshot.nq", b"<a> <b> <c> <g> .\n")
        .expect("write the snapshot");
    writer.write_rights_record().expect("write the rights record");
    writer.commit(token, || now).expect("commit");
}

/// The replacement record's text in `<root>/<shortcode>/`, `None` when there is none.
pub fn record(root: &Path, shortcode: &str) -> Option<String> {
    fs::read_to_string(root.join(shortcode).join(crate::record::RECORD_FILE)).ok()
}

/// The record's line for `generation` replaced at `now`.
pub fn line(generation: &str, now: DateTime<Utc>) -> String {
    format!("{generation} {}\n", now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// The names of the generation directories in `<root>/<shortcode>/`.
pub fn generations(root: &Path, shortcode: &str) -> BTreeSet<String> {
    let Ok(listing) = fs::read_dir(root.join(shortcode)) else {
        return BTreeSet::new();
    };
    listing
        .map(|entry| entry.expect("an entry"))
        .filter(|entry| entry.file_type().expect("its kind").is_dir())
        .map(|entry| entry.file_name().into_string().expect("a UTF-8 name"))
        .filter(|name| Generation::parse(name).is_some())
        .collect()
}

/// The names of the temporary token files, `.ready.*.tmp`, in `<root>/<shortcode>/`.
pub fn temp_tokens(root: &Path, shortcode: &str) -> BTreeSet<String> {
    let Ok(listing) = fs::read_dir(root.join(shortcode)) else {
        return BTreeSet::new();
    };
    listing
        .map(|entry| entry.expect("an entry").file_name().into_string().expect("a UTF-8 name"))
        .filter(|name| name.starts_with(".ready.") && name.ends_with(".tmp"))
        .collect()
}

pub fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|&name| name.to_owned()).collect()
}

/// The token file's bytes, or `None` if there is none.
pub fn token_bytes(root: &Path, shortcode: &str) -> Option<Vec<u8>> {
    fs::read(root.join(shortcode).join(TOKEN_FILE)).ok()
}

/// Places `token` and an empty generation directory for it, as an earlier bridge would have.
pub fn place(root: &Path, shortcode: &str, token: &ReadyToken) {
    let project = root.join(shortcode);
    fs::create_dir_all(project.join(token.provenance.generation.as_str())).expect("create the generation");
    fs::write(project.join(TOKEN_FILE), token.to_bytes()).expect("write the token");
}
