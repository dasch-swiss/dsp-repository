use std::fs;
use std::path::{Path, PathBuf};

use cpe_ports::contract::Violation;
use cpe_ports::{ArchiveProjection, ListNodeIri, ProjectionError, PropertyIri, ResourceIri};
use shared_stand_in::{Generation, Provenance, ReadyToken, TokenError, REPLACEMENT_RECORD_FILE};
use tempfile::TempDir;

use crate::{ArkError, InvalidFact, LiveArchiveProjection, SnapshotError};

/// The generation [`write_0803`] writes.
const GENERATION: &str = "20261120T010203Z-9f3a1c2e";
/// Another generation, for a project that holds two.
const OLDER: &str = "20261119T010155Z-0b1d2e3f";

/// Writes the Ready token of `shortcode` below `root`, naming `generation` in interim format
/// `version`.
fn write_token(root: &Path, shortcode: &str, generation: &str, version: u32) {
    let token = ReadyToken {
        provenance: Provenance {
            generation: Generation::parse(generation).expect("a generation name"),
            as_of: "2026-11-20T01:02:03Z".to_string(),
            server: "prod".to_string(),
            interim_format_version: version,
            transformation_version: 1,
            inputs_digest: format!("sha256:{}", "0".repeat(64)),
        },
        previous_generation: None,
    };
    let project = root.join(shortcode);
    fs::create_dir_all(&project).expect("create the project directory");
    fs::write(project.join(".ready"), token.to_bytes()).expect("write the token");
}

/// Writes `nquads` as the snapshot of `shortcode`'s `generation` below `root`, without a token.
fn write_snapshot(root: &Path, shortcode: &str, generation: &str, nquads: &str) {
    let dir = root.join(shortcode).join(generation);
    fs::create_dir_all(&dir).expect("create the generation directory");
    fs::write(dir.join("snapshot.nq"), nquads).expect("write the snapshot");
}

/// Writes `nquads` as the snapshot of project 0803 in [`GENERATION`], and a token naming it.
pub(crate) fn write_0803(dir: &TempDir, nquads: &str) {
    write_snapshot(dir.path(), "0803", GENERATION, nquads);
    write_token(dir.path(), "0803", GENERATION, 1);
}

/// The path of the snapshot [`write_0803`] writes.
fn snapshot_0803(dir: &TempDir) -> PathBuf {
    dir.path().join("0803").join(GENERATION).join("snapshot.nq")
}

/// The `SnapshotError` of a call refused as `Unavailable`; panics on any other error.
fn expect_unavailable(error: &ProjectionError) -> &SnapshotError {
    let ProjectionError::Unavailable(source) = error else {
        panic!("expected Unavailable, got {error:?}")
    };
    source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError")
}

/// Asserts that `error` is `Unavailable` because `file`, a file name in the directory, could not
/// be read.
fn assert_unreadable(error: &ProjectionError, file: &str) {
    let source = expect_unavailable(error);
    assert!(
        matches!(source, SnapshotError::Read { path, .. } if path.ends_with(file)),
        "{source:?}"
    );
}

const _: () = {
    const fn assert_send_sync_static<T: Send + Sync + 'static>() {}
    assert_send_sync_static::<SnapshotError>();
};

// Serving

#[test]
fn test_snapshot_known_shortcode_with_two_resources_serves_both() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/a3Lm> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/a3Lm> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/a3Lm> <http://www.w3.org/2000/01/rdf-schema#label> "Titelblatt" <urn:dsp:project:0803> .
        "#,
    );

    let snapshot = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect("a valid file is served");

    assert_eq!(snapshot.shortcode, "0803");
    let mut labels: Vec<(&str, &str)> = snapshot
        .resources
        .iter()
        .map(|resource| (resource.iri.as_str(), resource.label.as_str()))
        .collect();
    labels.sort_unstable();
    assert_eq!(
        labels,
        vec![
            ("http://rdfh.ch/0803/a3Lm", "Titelblatt"),
            ("http://rdfh.ch/0803/zR8c", "Zeitglöcklein")
        ]
    );
}

#[test]
fn test_snapshot_quad_written_twice_serves_one_fact() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        "#,
    );

    let snapshot = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect("a repeated quad is one fact");

    assert_eq!(snapshot.resources.len(), 1);
    assert_eq!(snapshot.resources[0].label, "Zeitglöcklein");
    assert_eq!(snapshot.resources[0].values.len(), 1);
}

#[test]
fn test_snapshot_file_changed_between_calls_serves_changed_content() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    let projection = LiveArchiveProjection::new(dir.path());
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Erste Fassung" <urn:dsp:project:0803> .
        "#,
    );
    let first = projection.snapshot("0803").expect("the first file is served");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zweite Fassung" <urn:dsp:project:0803> .
        "#,
    );

    let second = projection.snapshot("0803").expect("the changed file is served");

    assert_eq!(first.resources[0].label, "Erste Fassung");
    assert_eq!(second.resources[0].label, "Zweite Fassung");
}

/// A snapshot every test of this section serves when its token lets it.
const BOOK_0803: &str = r#"
<http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
<http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
<http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
"#;

fn assert_unknown_project(error: &ProjectionError, expected: &str) {
    assert!(
        matches!(error, ProjectionError::UnknownProject { shortcode } if shortcode == expected),
        "{error:?}"
    );
}

#[test]
fn test_snapshot_project_without_token_returns_unknown_project() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_snapshot(dir.path(), "0803", GENERATION, BOOK_0803);

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a project without a token is not known");

    assert_unknown_project(&error, "0803");
}

#[test]
fn test_snapshot_project_not_in_the_subtree_returns_unknown_project() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0804")
        .expect_err("0804 is not a known project");

    assert_unknown_project(&error, "0804");
}

/// The refused shortcodes name a project that would be served if the string were joined to the
/// root: a lower-case one under it, and one beside it.
#[test]
fn test_snapshot_refused_shortcode_returns_unknown_project_even_when_its_project_exists() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    let root = dir.path().join("sync");
    for (shortcode, below) in [("083c", root.as_path()), ("x", dir.path())] {
        write_snapshot(below, shortcode, GENERATION, BOOK_0803);
        write_token(below, shortcode, GENERATION, 1);
    }
    let projection = LiveArchiveProjection::new(&root);

    for shortcode in ["083c", "../x", ".."] {
        let error = projection.snapshot(shortcode).expect_err("a refused shortcode is not served");
        assert_unknown_project(&error, shortcode);
    }
}

#[test]
fn test_snapshot_malformed_token_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);
    fs::write(dir.path().join("0803/.ready"), "{}\n").expect("overwrite the token");

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a malformed token is not served");

    let source = expect_unavailable(&error);
    assert!(
        matches!(source, SnapshotError::Token { source: TokenError::Invalid(_), .. }),
        "{source:?}"
    );
}

// Provenance

#[test]
fn test_provenance_known_project_equals_its_tokens_provenance() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);

    let provenance = LiveArchiveProjection::new(dir.path())
        .provenance("0803")
        .expect("a valid token is read")
        .expect("0803 has a token");

    assert_eq!(
        provenance,
        cpe_ports::Provenance {
            generation: GENERATION.to_string(),
            as_of: "2026-11-20T01:02:03Z".to_string(),
            server: "prod".to_string(),
            interim_format_version: 1,
            transformation_version: 1,
            inputs_digest: format!("sha256:{}", "0".repeat(64)),
        }
    );
}

#[test]
fn test_provenance_project_without_token_is_none() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_snapshot(dir.path(), "0803", GENERATION, BOOK_0803);
    let projection = LiveArchiveProjection::new(dir.path());

    for shortcode in ["0803", "0804", "../x"] {
        assert_eq!(projection.provenance(shortcode).expect(shortcode), None, "{shortcode}");
    }
}

#[test]
fn test_location_present_project_directory_without_token_is_present() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);
    let projection = LiveArchiveProjection::new(dir.path());
    assert!(projection.location_present("0803"));

    fs::remove_file(dir.path().join("0803/.ready")).expect("remove the token");
    assert!(projection.location_present("0803"), "a removed token leaves the directory");
}

#[test]
fn test_location_present_deleted_directory_beside_another_project_is_present() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);

    assert!(LiveArchiveProjection::new(dir.path()).location_present("0805"));
}

#[test]
fn test_location_present_root_without_project_directories_or_missing_is_absent() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    fs::write(dir.path().join("0804"), "a file, not a directory").expect("write a file");
    fs::create_dir(dir.path().join("not-a-shortcode")).expect("create a directory");

    let projection = LiveArchiveProjection::new(dir.path());
    for shortcode in ["0805", "0804", "../x"] {
        assert!(!projection.location_present(shortcode), "{shortcode}");
    }
    assert!(!LiveArchiveProjection::new(dir.path().join("no-such-root")).location_present("0803"));
}

#[test]
fn test_provenance_malformed_token_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);
    fs::write(dir.path().join("0803/.ready"), "{}\n").expect("overwrite the token");

    let error = LiveArchiveProjection::new(dir.path())
        .provenance("0803")
        .expect_err("a malformed token has no provenance");

    let source = expect_unavailable(&error);
    assert!(
        matches!(source, SnapshotError::Token { source: TokenError::Invalid(_), .. }),
        "{source:?}"
    );
}

#[cfg(unix)]
#[test]
fn test_snapshot_symlinked_project_directory_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_snapshot(dir.path(), "elsewhere", GENERATION, BOOK_0803);
    write_token(dir.path(), "elsewhere", GENERATION, 1);
    std::os::unix::fs::symlink(dir.path().join("elsewhere"), dir.path().join("0803")).expect("symlink");

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a symlinked project is not served");

    let source = expect_unavailable(&error);
    assert!(
        matches!(source, SnapshotError::Token { source: TokenError::Unreadable(_), .. }),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_token_of_unread_format_version_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);
    write_token(dir.path(), "0803", GENERATION, 2);

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("format version 2 is not read");

    let source = expect_unavailable(&error);
    assert!(
        matches!(source, SnapshotError::UnreadableFormat { version: 2, .. }),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_token_naming_missing_generation_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_snapshot(dir.path(), "0803", OLDER, BOOK_0803);
    write_token(dir.path(), "0803", GENERATION, 1);

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a missing generation is not served");

    let source = expect_unavailable(&error);
    assert!(
        matches!(source, SnapshotError::MissingGeneration { path } if path.ends_with(GENERATION)),
        "{source:?}"
    );
}

#[cfg(unix)]
#[test]
fn test_snapshot_symlinked_generation_directory_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_snapshot(dir.path(), "0803", OLDER, BOOK_0803);
    write_token(dir.path(), "0803", GENERATION, 1);
    std::os::unix::fs::symlink(dir.path().join("0803").join(OLDER), dir.path().join("0803").join(GENERATION))
        .expect("symlink");

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a symlinked generation is not served");

    assert_unreadable(&error, GENERATION);
}

#[cfg(unix)]
#[test]
fn test_snapshot_symlinked_snapshot_file_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);
    let snapshot = snapshot_0803(&dir);
    let real = dir.path().join("real.nq");
    fs::rename(&snapshot, &real).expect("move the snapshot away");
    std::os::unix::fs::symlink(&real, &snapshot).expect("symlink");

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a symlinked snapshot is not served");

    assert_unreadable(&error, "snapshot.nq");
}

#[test]
fn test_snapshot_two_generations_serves_the_one_the_token_names() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_snapshot(dir.path(), "0803", OLDER, BOOK_0803);
    write_snapshot(
        dir.path(),
        "0803",
        GENERATION,
        &BOOK_0803.replace("Zeitglöcklein", "Neuere Fassung"),
    );
    write_token(dir.path(), "0803", OLDER, 1);

    let snapshot = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect("the named generation is served");

    assert_eq!(snapshot.resources[0].label, "Zeitglöcklein");
}

#[test]
fn test_snapshot_project_with_the_bridges_replacement_record_serves_the_named_generation() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_snapshot(dir.path(), "0803", OLDER, &BOOK_0803.replace("Zeitglöcklein", "Ersetzt"));
    write_0803(&dir, BOOK_0803);
    let record = format!("{OLDER} 2026-11-20T01:02:03Z\n");
    let project = dir.path().join("0803");
    fs::write(project.join(REPLACEMENT_RECORD_FILE), &record).expect("write the record");
    fs::write(project.join(format!("{REPLACEMENT_RECORD_FILE}.tmp")), &record).expect("write a leftover temp record");
    let projection = LiveArchiveProjection::new(dir.path());

    let snapshot = projection.snapshot("0803").expect("the named generation is served");

    assert_eq!(snapshot.resources[0].label, "Zeitglöcklein");
    let provenance = projection.provenance("0803").expect("readable").expect("known");
    assert_eq!(provenance.generation, GENERATION);
}

#[test]
fn test_snapshot_missing_file_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);
    fs::remove_file(snapshot_0803(&dir)).expect("remove the snapshot");

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a missing file is not served");

    assert_unreadable(&error, "snapshot.nq");
}

#[test]
fn test_snapshot_directory_in_place_of_file_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(&dir, BOOK_0803);
    fs::remove_file(snapshot_0803(&dir)).expect("remove the snapshot");
    fs::create_dir(snapshot_0803(&dir)).expect("create the directory");

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a directory is not served");

    assert_unreadable(&error, "snapshot.nq");
}

#[test]
fn test_snapshot_syntax_error_on_later_line_returns_unavailable_naming_line() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        concat!(
            r#"<http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> ."#,
            "\n",
            r#"<http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> ."#,
            "\n",
            r#"<http://rdfh.ch/0803/zR8c <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> ."#,
            "\n",
            r#"<http://rdfh.ch/0803/a3Lm> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> ."#,
            "\n",
        ),
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a syntax error is not served");

    assert!(error.to_string().contains("line 3"), "{error}");
    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(matches!(source, SnapshotError::Syntax { line: 3, .. }), "{source:?}");
}

#[test]
fn test_snapshot_quad_in_second_graph_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/a3Lm> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0804> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a second graph is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path, subject, reason: InvalidFact::ForeignGraph { graph } }
                if *path == snapshot_0803(&dir) && subject == "http://rdfh.ch/0803/a3Lm" && graph == "urn:dsp:project:0804"
        ),
        "{source:?}"
    );
    assert!(error.to_string().contains("snapshot.nq"), "{error}");
}

#[test]
fn test_snapshot_valid_file_without_resources_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben"@de <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a file without resources is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(matches!(source, SnapshotError::Empty { .. }), "{source:?}");
}

// Invalid facts

#[test]
fn test_snapshot_value_node_without_uuid_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { path: _, subject, reason: InvalidFact::MissingValueUuid } if subject == "urn:dsp:value:mK2x"),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_with_two_labels_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeytglöcklein" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedLabel } if subject == "http://rdfh.ch/0803/zR8c"),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_without_class_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { path: _, subject, reason: InvalidFact::MissingClass } if subject == "http://rdfh.ch/0803/zR8c"),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_iri_outside_rdfh_ch_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://example.org/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://example.org/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://example.org/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { path: _, subject, reason: InvalidFact::NoDataArk { reason: ArkError::NotResourceIri } } if subject == "http://example.org/zR8c"),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_id_with_dot_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR.8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR.8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR.8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { path: _, subject, reason: InvalidFact::NoDataArk { reason: ArkError::InvalidChar('.') } } if subject == "http://rdfh.ch/0803/zR.8c"),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_value_node_on_two_resources_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasCitation> <urn:dsp:value:Qx7d> <urn:dsp:project:0803> .
        <urn:dsp:value:Qx7d> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:Qx7d> <https://ontology.dasch.swiss/dao#valueHasUUID> "Qx7d" <urn:dsp:project:0803> .
        <urn:dsp:value:Qx7d> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasCitation> <urn:dsp:project:0803> .
        <urn:dsp:value:Qx7d> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "GW 4168" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/a3Lm> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/a3Lm> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/a3Lm> <http://www.w3.org/2000/01/rdf-schema#label> "Narrenschiff" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/a3Lm> <http://www.knora.org/ontology/0803/incunabula#hasCitation> <urn:dsp:value:Qx7d> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::DuplicateValueUuid { uuid } }
                if subject == "http://rdfh.ch/0803/zR8c" && uuid == "Qx7d"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_order_not_an_integer_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasOrder> "1.5"^^<http://www.w3.org/2001/XMLSchema#decimal> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:value:mK2x" && predicate == "https://ontology.dasch.swiss/dao#valueHasOrder" && lexical == "1.5"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_date_without_calendar_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:value:EDo-> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#valueHasUUID> "EDo-" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "JULIAN:1492 CE"^^<https://ontology.dasch.swiss/dao#date> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartJDN> "2266011"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndJDN> "2266376"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartPrecision> "YEAR" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndPrecision> "YEAR" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::IncompleteDate { missing } }
                if subject == "urn:dsp:value:EDo-" && missing == "https://ontology.dasch.swiss/dao#dateCalendar"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_value_naming_absent_node_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasColour> <urn:dsp:value:Lq9t> <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#valueHasUUID> "Lq9t" <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasColour> <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#sourceListNode> <http://rdfh.ch/lists/0803/rot7> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben"@de <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnknownListNode { node } }
                if subject == "urn:dsp:value:Lq9t" && node == "http://rdfh.ch/lists/0803/rot7"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_node_with_absent_parent_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#prefLabel> "Rot"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#broader> <http://rdfh.ch/lists/0803/Fk3a> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <https://ontology.dasch.swiss/dao#listNodePosition> "0"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnknownListParent { parent } }
                if subject == "http://rdfh.ch/lists/0803/rot7" && parent == "http://rdfh.ch/lists/0803/Fk3a"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_blank_node_resource_subject_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        _:q3 <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        _:q3 <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        _:q3 <http://www.w3.org/2000/01/rdf-schema#label> "Titelblatt" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { reason: InvalidFact::BlankNodeSubject, .. }),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_without_label_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { path: _, subject, reason: InvalidFact::MissingLabel } if subject == "http://rdfh.ch/0803/zR8c"),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_with_typed_label_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "7"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "http://rdfh.ch/0803/zR8c" && predicate == "http://www.w3.org/2000/01/rdf-schema#label" && lexical == "7"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_with_language_tagged_label_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein"@de <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { path: _, subject, reason: InvalidFact::TaggedLabel } if subject == "http://rdfh.ch/0803/zR8c"),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_value_node_with_two_values_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedValue } if subject == "urn:dsp:value:mK2x"),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_value_node_with_two_source_properties_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasCitation> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedSourceProperty } if subject == "urn:dsp:value:mK2x"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_jdn_beyond_i64_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:value:EDo-> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#valueHasUUID> "EDo-" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "JULIAN:1492 CE"^^<https://ontology.dasch.swiss/dao#date> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateCalendar> "JULIAN" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartJDN> "9223372036854775808"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndJDN> "2266376"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartPrecision> "YEAR" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndPrecision> "YEAR" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:value:EDo-" && predicate == "https://ontology.dasch.swiss/dao#dateStartJDN" && lexical == "9223372036854775808"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_date_without_end_bound_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:value:EDo-> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#valueHasUUID> "EDo-" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "JULIAN:1492 CE"^^<https://ontology.dasch.swiss/dao#date> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateCalendar> "JULIAN" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartJDN> "2266011"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartPrecision> "YEAR" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndPrecision> "YEAR" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::IncompleteDate { missing } }
                if subject == "urn:dsp:value:EDo-" && missing == "https://ontology.dasch.swiss/dao#dateEndJDN"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_date_with_unknown_calendar_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:value:EDo-> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#valueHasUUID> "EDo-" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "ISLAMIC:897"^^<https://ontology.dasch.swiss/dao#date> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateCalendar> "ISLAMIC" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartJDN> "2266011"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndJDN> "2266376"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartPrecision> "YEAR" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndPrecision> "YEAR" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnknownDateTerm { predicate, lexical } }
                if subject == "urn:dsp:value:EDo-" && predicate == "https://ontology.dasch.swiss/dao#dateCalendar" && lexical == "ISLAMIC"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_date_with_unknown_precision_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:value:EDo-> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#valueHasUUID> "EDo-" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "JULIAN:1492 CE"^^<https://ontology.dasch.swiss/dao#date> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateCalendar> "JULIAN" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartJDN> "2266011"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndJDN> "2266376"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartPrecision> "YEAR" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndPrecision> "CENTURY" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnknownDateTerm { predicate, lexical } }
                if subject == "urn:dsp:value:EDo-" && predicate == "https://ontology.dasch.swiss/dao#dateEndPrecision" && lexical == "CENTURY"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_value_node_without_value_or_list_node_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::MissingValueContent } if subject == "urn:dsp:value:mK2x"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_broken_value_node_on_annotation_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Randnotiz" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#commenting> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#hasComment> <urn:dsp:value:c0mM> <urn:dsp:project:0803> .
        <urn:dsp:value:c0mM> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:c0mM> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/knora-base#hasComment> <urn:dsp:project:0803> .
        <urn:dsp:value:c0mM> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Holzschnitt" <urn:dsp:project:0803> .
        <urn:dsp:value:c0mM> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Holzschnitt, koloriert" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a broken fact inside an annotation is refused");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(source, SnapshotError::Invalid { path: _, subject, reason: InvalidFact::MissingValueUuid } if subject == "urn:dsp:value:c0mM"),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_with_two_classes_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "http://rdfh.ch/0803/zR8c" && predicate == "https://ontology.dasch.swiss/dao#sourceClass"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_value_node_with_two_uuids_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "Bw4e" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "urn:dsp:value:mK2x" && predicate == "https://ontology.dasch.swiss/dao#valueHasUUID"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_value_node_with_two_orders_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasOrder> "2"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasOrder> "1"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "urn:dsp:value:mK2x" && predicate == "https://ontology.dasch.swiss/dao#valueHasOrder"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_with_two_seqnums_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#seqnum> "7"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#seqnum> "3"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "http://rdfh.ch/0803/pG4w" && predicate == "https://ontology.dasch.swiss/dao#seqnum"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_date_with_two_start_jdns_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:value:EDo3> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#valueHasUUID> "EDo3" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "JULIAN:1492 CE"^^<https://ontology.dasch.swiss/dao#date> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateCalendar> "JULIAN" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateStartJDN> "2266011"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateEndJDN> "2266376"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateStartPrecision> "YEAR" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateEndPrecision> "YEAR" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateStartJDN> "2266010"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "urn:dsp:value:EDo3" && predicate == "https://ontology.dasch.swiss/dao#dateStartJDN"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_value_with_two_list_nodes_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasColour> <urn:dsp:value:Lq9t> <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#valueHasUUID> "Lq9t" <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasColour> <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#sourceListNode> <http://rdfh.ch/lists/0803/rot7> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#prefLabel> "Rot"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/blau2> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/blau2> <http://www.w3.org/2004/02/skos/core#prefLabel> "Blau"@de <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#sourceListNode> <http://rdfh.ch/lists/0803/blau2> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "urn:dsp:value:Lq9t" && predicate == "https://ontology.dasch.swiss/dao#sourceListNode"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_node_with_two_parents_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#prefLabel> "Rot"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#broader> <http://rdfh.ch/lists/0803/Fk3a> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Aw1c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Aw1c> <http://www.w3.org/2004/02/skos/core#prefLabel> "Signale"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#broader> <http://rdfh.ch/lists/0803/Aw1c> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "http://rdfh.ch/lists/0803/rot7" && predicate == "http://www.w3.org/2004/02/skos/core#broader"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_node_with_two_positions_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#prefLabel> "Rot"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#broader> <http://rdfh.ch/lists/0803/Fk3a> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <https://ontology.dasch.swiss/dao#listNodePosition> "3"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <https://ontology.dasch.swiss/dao#listNodePosition> "0"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "http://rdfh.ch/lists/0803/rot7" && predicate == "https://ontology.dasch.swiss/dao#listNodePosition"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_representation_without_filename_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::IncompleteRepresentation { missing } }
                if subject == "urn:dsp:representation:sdSI" && missing == "https://ontology.dasch.swiss/dao#internalFilename"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_still_image_without_width_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#StillImageRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "8F1KTUpKKra-CaFgCYlt8im.jp2" <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#dimY> "5141"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::IncompleteRepresentation { missing } }
                if subject == "urn:dsp:representation:sdSI" && missing == "https://ontology.dasch.swiss/dao#dimX"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_still_image_without_height_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#dimX> "3297"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#StillImageRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "8F1KTUpKKra-CaFgCYlt8im.jp2" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::IncompleteRepresentation { missing } }
                if subject == "urn:dsp:representation:sdSI" && missing == "https://ontology.dasch.swiss/dao#dimY"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_file_with_two_copyright_holders_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Ga0Jw5YpN3s-Transkription.pdf" <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#copyrightHolder> "Public Domain" <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#copyrightHolder> "AI-Generated" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "urn:dsp:representation:sdSI"
                    && predicate == "https://ontology.dasch.swiss/dao#copyrightHolder"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_file_with_iri_as_copyright_holder_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Ga0Jw5YpN3s-Transkription.pdf" <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#copyrightHolder> <http://rdfh.ch/licenses/public-domain> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:representation:sdSI"
                    && predicate == "https://ontology.dasch.swiss/dao#copyrightHolder"
                    && lexical == "http://rdfh.ch/licenses/public-domain"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_file_with_language_tagged_author_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Ga0Jw5YpN3s-Transkription.pdf" <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#authorship> "John Tenniel"@en <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:representation:sdSI"
                    && predicate == "https://ontology.dasch.swiss/dao#authorship"
                    && lexical == "John Tenniel"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_representation_without_type_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Kd2bWq9-dok.pdf" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::IncompleteRepresentation { missing } }
                if subject == "urn:dsp:representation:sdSI" && missing == "https://ontology.dasch.swiss/dao#representationType"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_representation_not_typed_representation_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Kd2bWq9-dok.pdf" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnknownRepresentation { node } }
                if subject == "http://rdfh.ch/0803/pG4w" && node == "urn:dsp:representation:sdSI"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_representation_as_literal_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> "Kd2bWq9-dok.pdf" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnknownRepresentation { node } }
                if subject == "http://rdfh.ch/0803/pG4w" && node == "Kd2bWq9-dok.pdf"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_with_two_representations_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Kd2bWq9-dok.pdf" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:Ab7c> <urn:dsp:project:0803> .
        <urn:dsp:representation:Ab7c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:Ab7c> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:Ab7c> <https://ontology.dasch.swiss/dao#internalFilename> "Zt5mPq2-dok.pdf" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "http://rdfh.ch/0803/pG4w" && predicate == "https://ontology.dasch.swiss/dao#hasRepresentation"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_representation_with_two_filenames_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Zt5mPq2-dok.pdf" <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Kd2bWq9-dok.pdf" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::RepeatedPredicate { predicate } }
                if subject == "urn:dsp:representation:sdSI" && predicate == "https://ontology.dasch.swiss/dao#internalFilename"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_representation_filename_not_plain_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Kd2bWq9-dok.pdf"@de <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:representation:sdSI" && predicate == "https://ontology.dasch.swiss/dao#internalFilename" && lexical == "Kd2bWq9-dok.pdf"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_representation_type_as_literal_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> "DocumentRepresentation" <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Kd2bWq9-dok.pdf" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:representation:sdSI" && predicate == "https://ontology.dasch.swiss/dao#representationType" && lexical == "DocumentRepresentation"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_value_node_without_source_property_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::MissingSourceProperty }
                if subject == "urn:dsp:value:mK2x"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_source_property_differing_from_edge_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasCitation> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitSourceProperty { edge } }
                if subject == "urn:dsp:value:mK2x" && edge == "http://www.knora.org/ontology/0803/incunabula#title"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_value_node_under_two_edges_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasCitation> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitSourceProperty { edge } }
                if subject == "urn:dsp:value:mK2x" && edge == "http://www.knora.org/ontology/0803/incunabula#hasCitation"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_uuid_differing_from_node_iri_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "Qx7d" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitValueUuid { uuid } }
                if subject == "urn:dsp:value:mK2x" && uuid == "Qx7d"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_uuid_not_base64url_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x.1> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x.1> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x.1> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x.1" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x.1> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x.1> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitValueUuid { uuid } }
                if subject == "urn:dsp:value:mK2x.1" && uuid == "mK2x.1"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_uuid_not_plain_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x"@de <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:value:mK2x" && predicate == "https://ontology.dasch.swiss/dao#valueHasUUID" && lexical == "mK2x"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_value_with_rdf_value_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasColour> <urn:dsp:value:Lq9t> <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#valueHasUUID> "Lq9t" <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasColour> <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Rot" <urn:dsp:project:0803> .
        <urn:dsp:value:Lq9t> <https://ontology.dasch.swiss/dao#sourceListNode> <http://rdfh.ch/lists/0803/rot7> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#prefLabel> "Rot"@de <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::ListValueWithContent }
                if subject == "urn:dsp:value:Lq9t"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_value_as_iri_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasCitation> <urn:dsp:value:Bw4e> <urn:dsp:project:0803> .
        <urn:dsp:value:Bw4e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:Bw4e> <https://ontology.dasch.swiss/dao#valueHasUUID> "Bw4e" <urn:dsp:project:0803> .
        <urn:dsp:value:Bw4e> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasCitation> <urn:dsp:project:0803> .
        <urn:dsp:value:Bw4e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> <http://rdfh.ch/0803/a3Lm> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:value:Bw4e" && predicate == "http://www.w3.org/1999/02/22-rdf-syntax-ns#value" && lexical == "http://rdfh.ch/0803/a3Lm"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_boolean_not_canonical_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#isColoured> <urn:dsp:value:Hc5r> <urn:dsp:project:0803> .
        <urn:dsp:value:Hc5r> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:Hc5r> <https://ontology.dasch.swiss/dao#valueHasUUID> "Hc5r" <urn:dsp:project:0803> .
        <urn:dsp:value:Hc5r> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#isColoured> <urn:dsp:project:0803> .
        <urn:dsp:value:Hc5r> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "1"^^<http://www.w3.org/2001/XMLSchema#boolean> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:value:Hc5r" && predicate == "http://www.w3.org/1999/02/22-rdf-syntax-ns#value" && lexical == "1"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_integer_not_canonical_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasLeaves> <urn:dsp:value:Np8s> <urn:dsp:project:0803> .
        <urn:dsp:value:Np8s> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:Np8s> <https://ontology.dasch.swiss/dao#valueHasUUID> "Np8s" <urn:dsp:project:0803> .
        <urn:dsp:value:Np8s> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasLeaves> <urn:dsp:project:0803> .
        <urn:dsp:value:Np8s> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "+12"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:value:Np8s" && predicate == "http://www.w3.org/1999/02/22-rdf-syntax-ns#value" && lexical == "+12"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_decimal_not_canonical_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPrice> <urn:dsp:value:Wd3k> <urn:dsp:project:0803> .
        <urn:dsp:value:Wd3k> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:Wd3k> <https://ontology.dasch.swiss/dao#valueHasUUID> "Wd3k" <urn:dsp:project:0803> .
        <urn:dsp:value:Wd3k> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPrice> <urn:dsp:project:0803> .
        <urn:dsp:value:Wd3k> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "1.50"^^<http://www.w3.org/2001/XMLSchema#decimal> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:value:Wd3k" && predicate == "http://www.w3.org/1999/02/22-rdf-syntax-ns#value" && lexical == "1.50"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_decimal_not_a_number_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPrice> <urn:dsp:value:Wd3k> <urn:dsp:project:0803> .
        <urn:dsp:value:Wd3k> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:Wd3k> <https://ontology.dasch.swiss/dao#valueHasUUID> "Wd3k" <urn:dsp:project:0803> .
        <urn:dsp:value:Wd3k> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPrice> <urn:dsp:project:0803> .
        <urn:dsp:value:Wd3k> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "zwölf"^^<http://www.w3.org/2001/XMLSchema#decimal> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "urn:dsp:value:Wd3k" && predicate == "http://www.w3.org/1999/02/22-rdf-syntax-ns#value" && lexical == "zwölf"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_label_typed_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "7"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "http://rdfh.ch/lists/0803/Fk3a" && predicate == "http://www.w3.org/2004/02/skos/core#prefLabel" && lexical == "7"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_label_as_iri_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> <http://rdfh.ch/lists/0803/rot7> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "http://rdfh.ch/lists/0803/Fk3a" && predicate == "http://www.w3.org/2004/02/skos/core#prefLabel" && lexical == "http://rdfh.ch/lists/0803/rot7"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_node_with_two_labels_in_one_language_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Colours"@en <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farbtöne"@de <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::DuplicateListLabel }
                if subject == "http://rdfh.ch/lists/0803/Fk3a"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_list_node_with_two_untagged_labels_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farbtöne" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::DuplicateListLabel }
                if subject == "http://rdfh.ch/lists/0803/Fk3a"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_date_calendar_not_plain_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:value:EDo3> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#valueHasUUID> "EDo3" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "JULIAN:1492 CE"^^<https://ontology.dasch.swiss/dao#date> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateCalendar> "JULIAN"@en <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateStartJDN> "2266011"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateEndJDN> "2266376"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateStartPrecision> "YEAR" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo3> <https://ontology.dasch.swiss/dao#dateEndPrecision> "YEAR" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnknownDateTerm { predicate, lexical } }
                if subject == "urn:dsp:value:EDo3" && predicate == "https://ontology.dasch.swiss/dao#dateCalendar" && lexical == "JULIAN"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_blank_node_object_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasAuthor> _:b0 <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::BlankNodeObject }
                if subject == "http://rdfh.ch/0803/zR8c"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_resource_with_second_type_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::ExtraResourceType { class } }
                if subject == "http://rdfh.ch/0803/zR8c" && class == "http://www.w3.org/2004/02/skos/core#Concept"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_literal_under_link_predicate_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnfitLiteral { predicate, lexical } }
                if subject == "http://rdfh.ch/0803/zR8c" && predicate == "http://www.knora.org/ontology/0803/incunabula#title" && lexical == "Zeitglöcklein des Lebens"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_part_of_absent_resource_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#isPartOf> <http://rdfh.ch/0803/gOnE> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#seqnum> "12"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnknownParent { parent } }
                if subject == "http://rdfh.ch/0803/pG4w" && parent == "http://rdfh.ch/0803/gOnE"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_part_of_literal_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#isPartOf> "Zeitglöcklein" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::UnknownParent { parent } }
                if subject == "http://rdfh.ch/0803/pG4w" && parent == "Zeitglöcklein"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_root_list_node_with_position_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <https://ontology.dasch.swiss/dao#listNodePosition> "0"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben"@de <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::PositionedListRoot }
                if subject == "http://rdfh.ch/lists/0803/Fk3a"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_representation_on_two_resources_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "Kd2bWq9-dok.pdf" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Ba7x> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Ba7x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Ba7x> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Ba7x> <http://www.w3.org/2000/01/rdf-schema#label> "a1v" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason: InvalidFact::DuplicateRepresentation { node } }
                if subject == "http://rdfh.ch/0803/pG4w" && node == "urn:dsp:representation:sdSI"
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_without_motivation_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::MissingMotivation
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_with_two_motivations_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#highlighting> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#commenting> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::RepeatedPredicate { predicate: "http://www.w3.org/ns/oa#motivatedBy".to_string() }
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_with_unknown_motivation_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#tagging> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::UnknownMotivation { motivation: "http://www.w3.org/ns/oa#tagging".to_string() }
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_motivation_as_literal_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> "highlighting" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::UnfitLiteral { predicate: "http://www.w3.org/ns/oa#motivatedBy".to_string(), lexical: "highlighting".to_string() }
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_without_target_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#highlighting> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::MissingAnnotationTarget
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_target_as_literal_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> "http://rdfh.ch/0803/pG4w" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#highlighting> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::UnfitLiteral { predicate: "http://www.w3.org/ns/oa#hasTarget".to_string(), lexical: "http://rdfh.ch/0803/pG4w".to_string() }
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_target_not_a_resource_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/aBs3> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#highlighting> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::UnknownTarget { target: "http://rdfh.ch/0803/aBs3".to_string() }
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_target_untyped_value_node_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.knora.org/ontology/0803/incunabula#pagenum> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#pagenum> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#highlighting> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::UnknownTarget { target: "urn:dsp:value:mK2x".to_string() }
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_target_on_resource_not_typed_annotation_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/zR8c"
                    && *reason == InvalidFact::StrayAnnotationFact { predicate: "http://www.w3.org/ns/oa#hasTarget".to_string() }
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_motivation_on_value_node_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:value:mK2x> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#valueHasUUID> "mK2x" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#title> <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "Zeitglöcklein des Lebens" <urn:dsp:project:0803> .
        <urn:dsp:value:mK2x> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#commenting> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "urn:dsp:value:mK2x"
                    && *reason == InvalidFact::StrayAnnotationFact { predicate: "http://www.w3.org/ns/oa#motivatedBy".to_string() }
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_target_on_representation_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#hasRepresentation> <urn:dsp:representation:sdSI> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Representation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#representationType> <https://ontology.dasch.swiss/dao#DocumentRepresentation> <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <https://ontology.dasch.swiss/dao#internalFilename> "8F1KTUpKKra-CaFgCYlt8im.pdf" <urn:dsp:project:0803> .
        <urn:dsp:representation:sdSI> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "urn:dsp:representation:sdSI"
                    && *reason == InvalidFact::StrayAnnotationFact { predicate: "http://www.w3.org/ns/oa#hasTarget".to_string() }
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_not_typed_resource_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#highlighting> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::UnservedAnnotation
        ),
        "{source:?}"
    );
}

#[test]
fn test_snapshot_annotation_with_third_type_returns_unavailable() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/ns/oa#Annotation> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/2000/01/rdf-schema#label> "Hervorhebung" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.knora.org/ontology/knora-base#isRegionOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#hasTarget> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/ns/oa#motivatedBy> <http://www.w3.org/ns/oa#highlighting> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/Xr0e> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.knora.org/ontology/knora-base#Region> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("an invalid file is not served");

    let ProjectionError::Unavailable(source) = &error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    assert!(
        matches!(
            source,
            SnapshotError::Invalid { path: _, subject, reason }
                if subject == "http://rdfh.ch/0803/Xr0e"
                    && *reason == InvalidFact::ExtraResourceType { class: "http://www.knora.org/ontology/knora-base#Region".to_string() }
        ),
        "{source:?}"
    );
}

// The port's contract, run on every snapshot before it is served

/// The violations of a snapshot refused as `Contract` from [`snapshot_0803`]; panics on any other
/// result.
fn expect_contract_refusal(error: &ProjectionError) -> &[Violation] {
    let ProjectionError::Unavailable(source) = error else {
        panic!("expected Unavailable, got {error:?}")
    };
    let source = source.downcast_ref::<SnapshotError>().expect("the source is a SnapshotError");
    let SnapshotError::Contract { path, violations } = source else {
        panic!("expected Contract, got {source:?}")
    };
    assert!(path.ends_with("snapshot.nq"), "{path:?}");
    violations
}

#[test]
fn test_snapshot_inverted_date_returns_unavailable_naming_violation() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:value:EDo-> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Value> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#valueHasUUID> "EDo-" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#sourceProperty> <http://www.knora.org/ontology/0803/incunabula#hasPubdate> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <http://www.w3.org/1999/02/22-rdf-syntax-ns#value> "JULIAN:1492 CE"^^<https://ontology.dasch.swiss/dao#date> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateCalendar> "JULIAN" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartJDN> "2266376"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndJDN> "2266011"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateStartPrecision> "YEAR" <urn:dsp:project:0803> .
        <urn:dsp:value:EDo-> <https://ontology.dasch.swiss/dao#dateEndPrecision> "YEAR" <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a snapshot the contract rejects is not served");

    assert_eq!(
        expect_contract_refusal(&error),
        [Violation::InvertedDate {
            resource: ResourceIri("http://rdfh.ch/0803/zR8c".to_string()),
            property: PropertyIri("http://www.knora.org/ontology/0803/incunabula#hasPubdate".to_string()),
        }]
    );
}

#[test]
fn test_snapshot_part_of_cycle_returns_unavailable_naming_violation() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Page> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <http://www.w3.org/2000/01/rdf-schema#label> "a1r" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/pG4w> <https://ontology.dasch.swiss/dao#isPartOf> <http://rdfh.ch/0803/zR8c> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#isPartOf> <http://rdfh.ch/0803/pG4w> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a snapshot the contract rejects is not served");

    assert_eq!(
        expect_contract_refusal(&error),
        [Violation::MembershipCycle {
            resource: ResourceIri("http://rdfh.ch/0803/pG4w".to_string())
        }]
    );
}

#[test]
fn test_snapshot_list_node_cycle_returns_unavailable_naming_violation() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#prefLabel> "Rot"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#broader> <http://rdfh.ch/lists/0803/Fk3a> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <https://ontology.dasch.swiss/dao#listNodePosition> "0"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#broader> <http://rdfh.ch/lists/0803/rot7> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <https://ontology.dasch.swiss/dao#listNodePosition> "0"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a snapshot the contract rejects is not served");

    assert_eq!(
        expect_contract_refusal(&error),
        [Violation::ListNodeCycle {
            node: ListNodeIri("http://rdfh.ch/lists/0803/Fk3a".to_string())
        }]
    );
}

#[test]
fn test_snapshot_siblings_sharing_position_returns_unavailable_naming_violation() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_0803(
        &dir,
        r#"
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0803/incunabula#Book> <urn:dsp:project:0803> .
        <http://rdfh.ch/0803/zR8c> <http://www.w3.org/2000/01/rdf-schema#label> "Zeitglöcklein" <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/Fk3a> <http://www.w3.org/2004/02/skos/core#prefLabel> "Farben"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#prefLabel> "Rot"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <http://www.w3.org/2004/02/skos/core#broader> <http://rdfh.ch/lists/0803/Fk3a> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/rot7> <https://ontology.dasch.swiss/dao#listNodePosition> "1"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/bl4u> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://www.w3.org/2004/02/skos/core#Concept> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/bl4u> <http://www.w3.org/2004/02/skos/core#prefLabel> "Blau"@de <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/bl4u> <http://www.w3.org/2004/02/skos/core#broader> <http://rdfh.ch/lists/0803/Fk3a> <urn:dsp:project:0803> .
        <http://rdfh.ch/lists/0803/bl4u> <https://ontology.dasch.swiss/dao#listNodePosition> "1"^^<http://www.w3.org/2001/XMLSchema#integer> <urn:dsp:project:0803> .
        "#,
    );

    let error = LiveArchiveProjection::new(dir.path())
        .snapshot("0803")
        .expect_err("a snapshot the contract rejects is not served");

    assert_eq!(
        expect_contract_refusal(&error),
        [Violation::DuplicateSiblingPosition {
            parent: ListNodeIri("http://rdfh.ch/lists/0803/Fk3a".to_string()),
            position: 1,
            nodes: vec![
                ListNodeIri("http://rdfh.ch/lists/0803/bl4u".to_string()),
                ListNodeIri("http://rdfh.ch/lists/0803/rot7".to_string()),
            ],
        }]
    );
}

/// One resource of project 0804, as a file would hold it.
const ONE_0804: &str = concat!(
    "<http://rdfh.ch/0804/kP2s> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://ontology.dasch.swiss/dao#Resource> <urn:dsp:project:0804> .\n",
    "<http://rdfh.ch/0804/kP2s> <https://ontology.dasch.swiss/dao#sourceClass> <http://www.knora.org/ontology/0804/dokubib#Bild> <urn:dsp:project:0804> .\n",
    "<http://rdfh.ch/0804/kP2s> <http://www.w3.org/2000/01/rdf-schema#label> \"Bild\" <urn:dsp:project:0804> .\n",
);

#[test]
fn test_read_snapshot_syntax_error_names_the_path_and_line() {
    let stream = format!("{ONE_0804}<http://rdfh.ch/0804/kP2s not n-quads .\n");

    let error =
        crate::read_snapshot("0804", stream.as_bytes(), "data/0804.nq.gz").expect_err("a syntax error is not served");

    assert!(matches!(&error, SnapshotError::Syntax { line: 4, .. }), "{error:?}");
    assert!(error.to_string().starts_with("data/0804.nq.gz "), "{error}");
}

#[test]
fn test_read_snapshot_failing_reader_is_a_read_error() {
    struct Failing;
    impl std::io::Read for Failing {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("the stream broke"))
        }
    }

    let error = crate::read_snapshot("0804", Failing, "data/0804.nq.gz").expect_err("a failing reader is not served");

    assert!(
        matches!(&error, SnapshotError::Read { path, .. } if path == Path::new("data/0804.nq.gz")),
        "{error:?}"
    );
}

#[test]
fn test_read_snapshot_serves_what_the_same_file_serves() {
    let dir = tempfile::tempdir().expect("create a temp dir");
    write_snapshot(dir.path(), "0804", GENERATION, ONE_0804);
    write_token(dir.path(), "0804", GENERATION, 1);
    let path = dir.path().join("0804").join(GENERATION).join("snapshot.nq");
    let file = fs::File::open(&path).expect("open the snapshot file");

    let read = crate::read_snapshot("0804", file, &path).expect("the stream is served");
    let served = LiveArchiveProjection::new(dir.path())
        .snapshot("0804")
        .expect("the file is served");

    assert_eq!(read, served);
}

#[test]
fn test_read_snapshot_quad_in_another_graph_is_invalid() {
    let stream = ONE_0804.replace(
        "<urn:dsp:project:0804> .\n<http://rdfh.ch/0804/kP2s> <http://www.w3.org/2000",
        "<urn:dsp:project:0803> .\n<http://rdfh.ch/0804/kP2s> <http://www.w3.org/2000",
    );

    let error = crate::read_snapshot("0804", stream.as_bytes(), "0804.nq").expect_err("a foreign graph is not served");

    assert!(
        matches!(&error, SnapshotError::Invalid { reason: InvalidFact::ForeignGraph { .. }, .. }),
        "{error:?}"
    );
}
