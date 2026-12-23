use std::fs;
use std::path::Path;

use jiff::SignedDuration;

use crate::record::{delete_expired, RECORD_FILE, RECORD_TEMP};
use crate::test_support::{at, generation, generations, line, names, subtrees, GEN_A, GEN_B, GEN_C, SC};
use crate::{delete_temp_tokens, Subtree};

/// The readers know the record by `shared-stand-in`'s name and its temporary file by that name
/// with `.tmp`.
#[test]
fn test_the_temporary_record_is_the_shared_name_with_tmp() {
    assert_eq!(RECORD_TEMP, format!("{RECORD_FILE}.tmp"));
}

#[test]
fn test_delete_expired_record_survives_its_own_deletion_and_the_temp_token_cleanup() {
    let (_dir, subtrees) = subtrees();
    let root = subtrees.root(Subtree::Sync);
    let record = line(GEN_A, at(0)) + &line(GEN_C, at(30));
    let project = project_with(root, &[GEN_A, GEN_B, GEN_C], &record);
    for name in [".replaced.tmp", ".ready.x.tmp"] {
        fs::write(project.join(name), b"x").expect("write");
    }

    delete_expired(&project, &[generation(GEN_B)], at(61)).expect("settle");
    delete_temp_tokens(&project).expect("delete temporary tokens");

    assert_eq!(generations(root, SC), names(&[GEN_B, GEN_C]));
    assert_eq!(
        fs::read_to_string(project.join(RECORD_FILE)).expect("the record"),
        line(GEN_C, at(30))
    );
    assert!(!project.join(".ready.x.tmp").exists(), "the cleanup ran");
}

/// A project directory with the generations `names` and the record `record`.
fn project_with(root: &Path, names: &[&str], record: &str) -> std::path::PathBuf {
    let project = root.join(SC);
    for name in names {
        fs::create_dir_all(project.join(name)).expect("create a generation");
    }
    fs::write(project.join(RECORD_FILE), record).expect("write the record");
    project
}

#[test]
fn test_delete_expired_a_line_exactly_an_hour_old_stays_one_a_second_older_goes() {
    let (_dir, subtrees) = subtrees();
    let root = subtrees.root(Subtree::Sync);
    let record = line(GEN_A, at(0)) + &line(GEN_B, at(0) + SignedDuration::from_secs(1));
    let project = project_with(root, &[GEN_A, GEN_B, GEN_C], &record);

    let deleted =
        delete_expired(&project, &[generation(GEN_C)], at(60) + SignedDuration::from_secs(1)).expect("settle");

    assert_eq!(deleted, 1);
    assert_eq!(generations(root, SC), names(&[GEN_B, GEN_C]));
}

#[test]
fn test_delete_expired_stamps_a_generation_with_whole_seconds_and_z() {
    let (_dir, subtrees) = subtrees();
    let project = project_with(subtrees.root(Subtree::Sync), &[GEN_A], "");

    delete_expired(&project, &[], "2026-11-20T01:00:05.999Z".parse().unwrap()).expect("settle");

    assert_eq!(
        fs::read_to_string(project.join(RECORD_FILE)).expect("the record"),
        format!("{GEN_A} 2026-11-20T01:00:05.999Z\n")
    );
}

#[test]
fn test_delete_expired_record_that_is_not_a_regular_file_keeps_every_generation() {
    let (dir, subtrees) = subtrees();
    let root = subtrees.root(Subtree::Sync);
    let project = project_with(root, &[GEN_A, GEN_B], "");
    let elsewhere = dir.path().join("elsewhere");
    fs::write(&elsewhere, line(GEN_A, at(0))).expect("write");
    fs::remove_file(project.join(RECORD_FILE)).expect("remove");
    std::os::unix::fs::symlink(&elsewhere, project.join(RECORD_FILE)).expect("symlink");

    delete_expired(&project, &[generation(GEN_B)], at(200)).expect("settle");

    assert_eq!(generations(root, SC), names(&[GEN_A, GEN_B]));
    assert_eq!(
        fs::read_to_string(&elsewhere).expect("read"),
        line(GEN_A, at(0)),
        "the target is untouched"
    );
    assert_eq!(
        fs::read_to_string(project.join(RECORD_FILE)).expect("the record"),
        line(GEN_A, at(200)),
        "replaced by a record of its own"
    );
}

#[test]
fn test_delete_expired_record_write_fails_expired_generations_still_go() {
    let (_dir, subtrees) = subtrees();
    let root = subtrees.root(Subtree::Sync);
    let project = project_with(root, &[GEN_A, GEN_B, GEN_C], &line(GEN_A, at(0)));
    // The temporary record cannot be written over a non-empty directory.
    fs::create_dir(project.join(".replaced.tmp")).expect("block the record");
    fs::write(project.join(".replaced.tmp").join("x"), b"x").expect("write");

    let deleted = delete_expired(&project, &[generation(GEN_C)], at(61)).expect("the failure is logged");

    assert_eq!(deleted, 1);
    assert_eq!(generations(root, SC), names(&[GEN_B, GEN_C]));
}

#[test]
fn test_delete_expired_record_above_the_size_cap_keeps_every_generation() {
    let (_dir, subtrees) = subtrees();
    let root = subtrees.root(Subtree::Sync);
    let record = line(GEN_A, at(0)).repeat(64 * 1024 / line(GEN_A, at(0)).len() + 1);
    let project = project_with(root, &[GEN_A, GEN_B], &record);

    delete_expired(&project, &[generation(GEN_B)], at(200)).expect("settle");

    assert_eq!(generations(root, SC), names(&[GEN_A, GEN_B]));
}

#[test]
fn test_delete_expired_reads_a_line_with_whole_seconds() {
    let (_dir, subtrees) = subtrees();
    let record = format!("{GEN_A} 2026-11-20T01:00:05Z\n");
    let project = project_with(subtrees.root(Subtree::Sync), &[GEN_A], &record);

    let deleted = delete_expired(&project, &[], "2026-11-20T02:00:05.001Z".parse().unwrap()).expect("settle");

    assert_eq!(deleted, 1);
}
