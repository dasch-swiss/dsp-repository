//! `tei_compare` prints what a read-model directory serves differently from
//! another and exits 0 when nothing differs, 1 when something does, 2 when
//! the directories cannot be compared.

#![allow(clippy::disallowed_methods)]

use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

/// The fixture rebuilt and published under the Shortcode `0001`.
fn bundle() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    datei_server_testing::fixture_model(dir.path(), "0001");
    dir
}

fn tei_compare(baseline: &Path, candidate: &Path, sc: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tei_compare"))
        .arg("--baseline")
        .arg(baseline)
        .arg("--candidate")
        .arg(candidate)
        .args(["--shortcode", sc, "--query", "Hello"])
        .output()
        .expect("run tei_compare")
}

#[test]
fn a_bundle_against_a_copy_of_itself_exits_0() {
    let (a, b) = (bundle(), bundle());
    let out = tei_compare(a.path(), b.path(), "0001");
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stdout));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "0 changed, 0 added, 0 removed\n");
}

#[test]
fn a_changed_unit_exits_1_and_names_the_route() {
    let (a, b) = (bundle(), bundle());
    let conn = rusqlite::Connection::open(b.path().join("0001.sqlite")).expect("open");
    conn.execute_batch("UPDATE views SET label = 'Renamed' WHERE name = 'driven';")
        .expect("edit");
    drop(conn);
    let out = tei_compare(a.path(), b.path(), "0001");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("changed /0001/driven/chunk/0 (200 → 200)"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn bundles_without_the_shortcode_exit_2() {
    let a = bundle();
    let out = tei_compare(a.path(), a.path(), "FFFF");
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("neither directory serves the Shortcode FFFF"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
