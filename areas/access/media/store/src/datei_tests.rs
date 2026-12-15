use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

use datei_ports::{ChangeListener, DateiFiles, LogicalPath, PortError, Shortcode};
use datei_ports_fake::contract::{self, Generation, Harness};
use serde_json::json;
use shared_stand_in::{Generation as GenerationName, Provenance, ReadyToken};
use tempfile::TempDir;

use super::{LiveDateiFiles, ManifestError};

const GENERATION: &str = "20261120T010203Z-9f3a1c2e";

fn sc(s: &str) -> Shortcode {
    s.parse().expect("a test shortcode")
}

fn path(s: &str) -> LogicalPath {
    LogicalPath::new(s).expect("a test logical path")
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("create the directories");
    fs::write(path, bytes).expect("write the fixture");
}

/// Makes `generation` the current one of `shortcode` below `root`, as the bridge does: the
/// generation's directory first, then the Ready token replaced.
fn write_token(root: &Path, shortcode: &str, generation: &str) {
    let token = ReadyToken {
        provenance: Provenance {
            generation: GenerationName::parse(generation).expect("a generation name"),
            as_of: "2026-11-20T01:02:03Z".to_string(),
            server: "test".to_string(),
            interim_format_version: 1,
            transformation_version: 1,
            inputs_digest: format!("sha256:{}", "0".repeat(64)),
        },
        previous_generation: None,
    };
    let ready = root.join(shortcode).join(".ready");
    let staged = root.join(shortcode).join(".ready.new");
    write(&staged, &token.to_bytes());
    fs::rename(staged, ready).expect("replace the token");
}

fn manifest(files: &serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"format": "file-manifest", "version": 1, "files": files})).expect("JSON")
}

/// The contract's harness: each publish writes a new generation, its files under flat Stored
/// names, and replaces the token.
struct BridgeHarness {
    root: TempDir,
    files: LiveDateiFiles,
    published: u32,
    /// Per project, the current generation's directory and each path's Stored name.
    current: BTreeMap<Shortcode, (PathBuf, BTreeMap<LogicalPath, String>)>,
}

impl BridgeHarness {
    fn new() -> Self {
        let root = TempDir::new().expect("a temporary directory");
        let files = LiveDateiFiles::new(root.path());
        Self { root, files, published: 0, current: BTreeMap::new() }
    }
}

impl Harness for BridgeHarness {
    fn files(&self) -> &dyn DateiFiles {
        &self.files
    }

    fn publish(&mut self, shortcode: &Shortcode, generation: &Generation) {
        self.published += 1;
        let name = format!("20261120T0102{:02}Z-9f3a1c2e", self.published);
        let dir = self.root.path().join(shortcode.as_str()).join(&name);
        write(&dir.join("file-layout.xml"), &generation.layout);
        if let Some(configuration) = &generation.configuration {
            write(&dir.join("datei.toml"), configuration);
        }
        let mut stored = BTreeMap::new();
        let mut entries = Vec::new();
        for (index, (path, bytes)) in generation.files.iter().enumerate() {
            let name = format!("s{index}.bin");
            write(&dir.join(&name), bytes);
            entries.push(json!({"key": path.as_str(), "iri": format!("http://rdfh.ch/{index}"), "stored": name}));
            stored.insert(path.clone(), name);
        }
        write(&dir.join("file-manifest.json"), &manifest(&json!(entries)));
        write_token(self.root.path(), shortcode.as_str(), &name);
        self.current.insert(shortcode.clone(), (dir, stored));
    }

    /// A directory in the file's place: unreadable for every user, root included.
    fn make_unavailable(&mut self, shortcode: &Shortcode, path: &LogicalPath) -> bool {
        let (dir, stored) = &self.current[shortcode];
        let file = dir.join(&stored[path]);
        fs::remove_file(&file).expect("remove the file");
        fs::create_dir(&file).expect("a directory in its place");
        true
    }
}

#[test]
fn test_the_adapter_passes_the_port_contract_generation_pin_included() {
    let failures = contract::check(&mut BridgeHarness::new());

    assert!(failures.is_empty(), "{failures:#?}");
}

/// A project `0801` below a new root, its generation holding `datei.toml`, `file-layout.xml`, the
/// given manifest and the given Stored files.
fn project_with(manifest_bytes: &[u8], stored: &[(&str, &str)]) -> (TempDir, LiveDateiFiles) {
    let root = TempDir::new().expect("a temporary directory");
    let dir = root.path().join("0801").join(GENERATION);
    write(&dir.join("datei.toml"), b"[meta]\n");
    write(&dir.join("file-layout.xml"), b"<listBibl/>");
    write(&dir.join("file-manifest.json"), manifest_bytes);
    for (name, contents) in stored {
        write(&dir.join(name), contents.as_bytes());
    }
    write_token(root.path(), "0801", GENERATION);
    let files = LiveDateiFiles::new(root.path());
    (root, files)
}

/// The manifest error `project()` refused the project with.
fn refusal(files: &LiveDateiFiles) -> ManifestError {
    match files.project(&sc("0801")) {
        Err(PortError::Unavailable { path: None, source }) => {
            *source.downcast::<ManifestError>().expect("a manifest error")
        }
        Err(other) => panic!("not a manifest refusal: {other:?}"),
        Ok(_) => panic!("the manifest was accepted"),
    }
}

#[test]
fn test_manifest_maps_keys_with_a_space_an_umlaut_and_one_base_name_twice_to_flat_stored_names() {
    let manifest_bytes = manifest(&json!([
        {"key": "tei/Brief an Ida.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml"},
        {"key": "tei/Zürich/Brief.xml", "iri": "http://rdfh.ch/2", "stored": "Ab2.xml"},
        {"key": "tei/Bern/Brief.xml", "iri": "http://rdfh.ch/3", "stored": "Ab3.xml"},
    ]));
    let (_root, files) = project_with(&manifest_bytes, &[("Ab1.xml", "ida"), ("Ab2.xml", "zh"), ("Ab3.xml", "be")]);
    let source = files.project(&sc("0801")).expect("a source");

    assert_eq!(source.file(&path("tei/Brief an Ida.xml")).expect("served"), b"ida");
    assert_eq!(source.file(&path("tei/Zürich/Brief.xml")).expect("served"), b"zh");
    assert_eq!(source.file(&path("tei/Bern/Brief.xml")).expect("served"), b"be");
}

#[test]
fn test_two_keys_of_one_resource_share_its_stored_name() {
    let manifest_bytes = manifest(&json!([
        {"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml"},
        {"key": "copy/a.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml"},
    ]));
    let (_root, files) = project_with(&manifest_bytes, &[("Ab1.xml", "one")]);
    let source = files.project(&sc("0801")).expect("a source");

    assert_eq!(source.file(&path("copy/a.xml")).expect("served"), b"one");
}

#[test]
fn test_an_entry_without_an_iri_serves_the_shipped_file_by_its_key() {
    let manifest_bytes = manifest(&json!([
        {"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml"},
        {"key": "config/images.toml", "stored": "keller-images.toml"},
    ]));
    let (_root, files) = project_with(&manifest_bytes, &[("Ab1.xml", "one"), ("keller-images.toml", "[images]")]);
    let source = files.project(&sc("0801")).expect("a source");

    assert_eq!(source.file(&path("config/images.toml")).expect("served"), b"[images]");
}

#[test]
fn test_a_layout_entry_the_manifest_does_not_hold_is_not_found_naming_it() {
    let manifest_bytes = manifest(&json!([{"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml"}]));
    let (_root, files) = project_with(&manifest_bytes, &[("Ab1.xml", "one"), ("b.xml", "not mapped")]);
    let source = files.project(&sc("0801")).expect("a source");

    let result = source.file(&path("b.xml"));
    assert!(
        matches!(&result, Err(PortError::NotFound { path: Some(got) }) if got.as_str() == "b.xml"),
        "{result:?}"
    );
}

#[test]
fn test_an_iiif_entry_where_a_file_is_expected_is_refused_naming_its_key() {
    let manifest_bytes = manifest(&json!([
        {"key": "img/p1.jpg", "iri": "http://rdfh.ch/1", "iiif": "https://iiif.example/0801/p1.jp2"},
    ]));
    let (_root, files) = project_with(&manifest_bytes, &[]);
    let source = files.project(&sc("0801")).expect("a source");

    match source.file(&path("img/p1.jpg")) {
        Err(PortError::Unavailable { path: Some(got), source }) => {
            assert_eq!(got.as_str(), "img/p1.jpg");
            assert!(source.to_string().contains("\"img/p1.jpg\""), "{source}");
        }
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn test_manifests_the_adapter_refuses_each_refuse_the_project_naming_the_key() {
    let cases = [
        (
            json!([
                {"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml"},
                {"key": "a.xml", "iri": "http://rdfh.ch/2", "stored": "Ab2.xml"},
            ]),
            ManifestError::DuplicateKey("a.xml".into()),
        ),
        (
            json!([
                {"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml"},
                {"key": "b.xml", "iri": "http://rdfh.ch/2", "stored": "ab1.XML"},
            ]),
            ManifestError::DuplicateStored("b.xml".into()),
        ),
        (
            json!([
                {"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml"},
                {"key": "b.toml", "stored": "Ab1.xml"},
            ]),
            ManifestError::DuplicateStored("b.toml".into()),
        ),
        (
            json!([
                {"key": "a.toml", "stored": "images.toml"},
                {"key": "b.toml", "iri": "http://rdfh.ch/1", "stored": "images.toml"},
            ]),
            ManifestError::DuplicateStored("b.toml".into()),
        ),
        (
            json!([
                {"key": "a.toml", "stored": "images.toml"},
                {"key": "b.toml", "stored": "images.toml"},
            ]),
            ManifestError::DuplicateStored("b.toml".into()),
        ),
        (
            json!([
                {"key": "a.toml", "stored": "Images.toml"},
                {"key": "b.toml", "iri": "http://rdfh.ch/1", "stored": "images.TOML"},
            ]),
            ManifestError::DuplicateStored("b.toml".into()),
        ),
        (
            json!([{"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "file-manifest.json"}]),
            ManifestError::StoredName("a.xml".into()),
        ),
        (
            json!([{"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "../0802/x.xml"}]),
            ManifestError::StoredName("a.xml".into()),
        ),
        (
            json!([{"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml", "iiif": "https://iiif.example/x"}]),
            ManifestError::Target("a.xml".into()),
        ),
        (json!([{"key": "a.toml"}]), ManifestError::Target("a.toml".into())),
        (
            json!([{"key": "p1.jpg", "iiif": "https://iiif.example/0801/p1.jp2"}]),
            ManifestError::Target("p1.jpg".into()),
        ),
    ];
    for (files_json, expected) in cases {
        let (_root, files) = project_with(&manifest(&files_json), &[]);

        assert_eq!(refusal(&files), expected, "{files_json}");
    }
}

#[test]
fn test_a_stored_name_that_takes_the_configuration_or_layout_name_refuses_the_project() {
    for name in ["datei.toml", "File-Layout.XML"] {
        let files_json = json!([{"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": name}]);
        let (_root, files) = project_with(&manifest(&files_json), &[]);

        assert_eq!(refusal(&files), ManifestError::StoredName("a.xml".into()), "{name}");
    }
}

#[test]
fn test_a_manifest_of_another_format_or_version_or_unparseable_or_missing_refuses_the_project() {
    let cases: [(&[u8], ManifestError); 4] = [
        (br#"{"format":"file-mapping","version":1,"files":[]}"#, ManifestError::Format),
        (br#"{"format":"file-manifest","version":2,"files":[]}"#, ManifestError::Format),
        (br#"{"format":"file-manifest","version":1,"files":"#, ManifestError::Unparseable),
        (
            br#"{"format":"file-manifest","version":1,"files":[{"iri":"http://rdfh.ch/1","stored":"Ab1.xml"}]}"#,
            ManifestError::Unparseable,
        ),
    ];
    for (bytes, expected) in cases {
        let (_root, files) = project_with(bytes, &[]);

        assert_eq!(refusal(&files), expected, "{}", String::from_utf8_lossy(bytes));
    }

    let (root, files) = project_with(b"", &[]);
    fs::remove_file(root.path().join("0801").join(GENERATION).join("file-manifest.json")).expect("remove");
    assert_eq!(refusal(&files), ManifestError::Missing);
}

#[test]
fn test_projects_lists_only_a_known_project_whose_generation_holds_the_configuration() {
    let root = TempDir::new().expect("a temporary directory");
    let listed = root.path().join("0801").join(GENERATION);
    write(&listed.join("datei.toml"), b"");
    write_token(root.path(), "0801", GENERATION);
    // No token.
    write(&root.path().join("0802").join(GENERATION).join("datei.toml"), b"");
    // A generation without the configuration.
    write(&root.path().join("0803").join(GENERATION).join("config.kdl"), b"");
    write_token(root.path(), "0803", GENERATION);
    // Names that are no shortcode, each with a token and a configuration.
    for name in ["080a", "notes"] {
        write(&root.path().join(name).join(GENERATION).join("datei.toml"), b"");
        write_token(root.path(), name, GENERATION);
    }

    let projects = LiveDateiFiles::new(root.path()).projects().expect("listed");

    assert_eq!(projects, [sc("0801")]);
}

#[cfg(unix)]
#[test]
fn test_projects_leaves_out_a_project_whose_token_names_no_real_generation_directory() {
    let root = TempDir::new().expect("a temporary directory");
    write(&root.path().join("0801").join(GENERATION).join("datei.toml"), b"");
    write_token(root.path(), "0801", GENERATION);
    // A generation that is a symlink to a directory holding the configuration.
    let elsewhere = root.path().join("elsewhere");
    write(&elsewhere.join("datei.toml"), b"");
    fs::create_dir_all(root.path().join("0802")).expect("the project directory");
    std::os::unix::fs::symlink(&elsewhere, root.path().join("0802").join(GENERATION)).expect("symlink");
    write_token(root.path(), "0802", GENERATION);
    // A token naming a generation that does not exist: left out before the check too, now logged.
    write_token(root.path(), "0803", GENERATION);

    let projects = LiveDateiFiles::new(root.path()).projects().expect("listed");

    assert_eq!(projects, [sc("0801")]);
}

#[test]
fn test_a_missing_root_lists_no_project() {
    let root = TempDir::new().expect("a temporary directory");

    let projects = LiveDateiFiles::new(root.path().join("absent")).projects();

    assert!(matches!(&projects, Ok(listed) if listed.is_empty()), "{projects:?}");
}

#[test]
fn test_a_project_without_a_token_is_an_unknown_project() {
    let root = TempDir::new().expect("a temporary directory");
    write(&root.path().join("0801").join(GENERATION).join("datei.toml"), b"");

    let result = LiveDateiFiles::new(root.path()).project(&sc("0801"));

    assert!(matches!(&result, Err(PortError::UnknownProject { shortcode }) if *shortcode == sc("0801")));
}

#[cfg(unix)]
#[test]
fn test_a_stored_name_that_is_a_symlink_is_not_found() {
    let manifest_bytes = manifest(&json!([{"key": "a.xml", "iri": "http://rdfh.ch/1", "stored": "Ab1.xml"}]));
    let (root, files) = project_with(&manifest_bytes, &[("elsewhere.xml", "outside")]);
    let dir = root.path().join("0801").join(GENERATION);
    std::os::unix::fs::symlink(dir.join("elsewhere.xml"), dir.join("Ab1.xml")).expect("symlink");
    let source = files.project(&sc("0801")).expect("a source");

    let result = source.file(&path("a.xml"));

    assert!(matches!(&result, Err(PortError::NotFound { .. })), "{result:?}");
}

#[derive(Default)]
struct Recording(Mutex<Vec<Shortcode>>);

impl ChangeListener for Recording {
    fn changed(&self, shortcode: &Shortcode) {
        self.0.lock().unwrap().push(shortcode.clone());
    }
}

/// Catches the adapter not starting the poll, or not forwarding its announcements to a listener;
/// the poll's own behaviour is tested in `shared-stand-in`.
#[test]
fn test_subscribe_token_written_after_is_announced_to_every_listener() {
    let root = TempDir::new().expect("a temporary directory");
    let files = LiveDateiFiles::new(root.path()).with_poll_interval(Duration::from_millis(50));
    let (first, second) = (Arc::new(Recording::default()), Arc::new(Recording::default()));
    files.subscribe(first.clone());
    files.subscribe(second.clone());

    write_token(root.path(), "0801", GENERATION);

    let deadline = Instant::now() + Duration::from_secs(2);
    let told = || !first.0.lock().unwrap().is_empty() && !second.0.lock().unwrap().is_empty();
    while !told() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*first.0.lock().unwrap(), [sc("0801")]);
    assert_eq!(*second.0.lock().unwrap(), [sc("0801")]);
}
