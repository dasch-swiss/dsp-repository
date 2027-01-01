use std::fs;

use tempfile::TempDir;

use crate::{EmptyRecords, StoreError};

fn records() -> (TempDir, EmptyRecords) {
    let dir = TempDir::new().expect("a temporary directory");
    let records = EmptyRecords::beside(&dir.path().join("vre-bridge.lock"));
    (dir, records)
}

#[test]
fn test_an_empty_record_is_one_file_per_project_beside_the_lock_until_it_is_deleted() {
    let (dir, records) = records();
    assert_eq!(records.read("0803"), None);
    records.delete("0803").expect("nothing to delete");

    records.write("0803", "first\n").expect("write");
    records.write("0803", "second\n").expect("write again");
    records.write("0854", "other\n").expect("write");

    let path = dir.path().join("vre-bridge.lock.empty.0803");
    assert_eq!(fs::read_to_string(&path).expect("the record"), "second\n");
    assert_eq!(records.read("0803").as_deref(), Some("second\n"));
    records.delete("0803").expect("delete");
    assert_eq!((records.read("0803"), records.read("0854").as_deref()), (None, Some("other\n")));
    assert!(!path.exists());
}

#[test]
fn test_an_empty_record_that_cannot_be_read_counts_as_none() {
    let (dir, records) = records();
    fs::create_dir(dir.path().join("vre-bridge.lock.empty.0803")).expect("a directory in its place");
    assert_eq!(records.read("0803"), None);
    fs::write(dir.path().join("vre-bridge.lock.empty.0854"), [0xff]).expect("not UTF-8");
    assert_eq!(records.read("0854"), None);
}

#[test]
fn test_an_empty_record_is_written_for_a_shortcode_alone() {
    let (dir, records) = records();
    for name in ["", "../x", "0803.tmp", "080"] {
        assert!(matches!(records.write(name, "x"), Err(StoreError::Shortcode(_))), "{name:?}");
        assert!(matches!(records.delete(name), Err(StoreError::Shortcode(_))), "{name:?}");
        assert_eq!(records.read(name), None);
    }
    assert_eq!(fs::read_dir(dir.path()).expect("list").count(), 0);
}

#[test]
fn test_delete_unlisted_deletes_the_empty_records_of_projects_off_the_allowlist_alone() {
    let (dir, records) = records();
    for shortcode in ["0803", "0854"] {
        records.write(shortcode, "x").expect("write");
    }
    let others = [
        "vre-bridge.lock",
        "vre-bridge.lock.nightly",
        "vre-bridge.lock.empty.notes",
        "other.empty.0854",
    ];
    for name in others {
        fs::write(dir.path().join(name), "x").expect("write");
    }

    records.delete_unlisted(&[]).expect("nothing for an empty allowlist");
    assert!(records.read("0854").is_some());
    records.delete_unlisted(&["0803".to_owned()]).expect("delete");

    assert_eq!((records.read("0803").is_some(), records.read("0854")), (true, None));
    for name in others {
        assert!(dir.path().join(name).exists(), "{name}");
    }
}
