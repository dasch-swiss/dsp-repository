//! `ProjectFiles` over a `FileSource`: the layout by role, each file by
//! logical path.

use std::collections::HashMap;
use std::io;

use datei_core::files::{ContentHash, FileLayout, FileRole, LayoutEntry, LogicalPath, ProjectFiles, ProjectFilesError};
use datei_core_testing::ProjectBuilder;
use datei_ports::{FileSource, PortError};

fn path(s: &str) -> LogicalPath {
    LogicalPath::new(s).unwrap()
}

/// A layout and files by logical path; a path in `unavailable` fails as
/// the disk would.
#[derive(Default)]
struct Stored {
    layout: Option<String>,
    files: HashMap<String, Vec<u8>>,
    unavailable: Vec<String>,
}

impl Stored {
    fn with_layout(mut self, xml: String) -> Self {
        self.layout = Some(xml);
        self
    }

    fn with(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.files.insert(path.to_string(), bytes.into());
        self
    }
}

impl FileSource for Stored {
    fn layout(&self) -> Result<Vec<u8>, PortError> {
        self.layout
            .clone()
            .map(String::into_bytes)
            .ok_or(PortError::NotFound { path: None })
    }

    fn configuration(&self) -> Result<Vec<u8>, PortError> {
        Err(PortError::NotFound { path: None })
    }

    fn file(&self, path: &LogicalPath) -> Result<Vec<u8>, PortError> {
        if self.unavailable.iter().any(|p| p == path.as_str()) {
            return Err(PortError::unavailable(Some(path.clone()), io::Error::other("the disk failed")));
        }
        self.files
            .get(path.as_str())
            .cloned()
            .ok_or_else(|| PortError::NotFound { path: Some(path.clone()) })
    }
}

/// A layout of `entries`, each with the hash of its bytes.
fn layout(entries: &[(&str, FileRole, &str)]) -> String {
    let mut layout = FileLayout::new();
    for (p, role, bytes) in entries {
        layout
            .insert(LayoutEntry {
                path: path(p),
                role: *role,
                hash: Some(ContentHash::of(bytes.as_bytes())),
            })
            .unwrap();
    }
    layout.to_tei()
}

#[test]
fn a_built_project_serves_the_layout_by_role_and_each_file_by_path() {
    let mut files = ProjectBuilder::new();
    files.insert(path("tei/a.xml"), FileRole::Edition, b"<TEI/>".to_vec()).unwrap();
    files
        .insert(path("odd/a.odd"), FileRole::Odd, b"<schemaSpec/>".to_vec())
        .unwrap();
    files.insert(path("css/a.css"), FileRole::Css, b"p {}".to_vec()).unwrap();

    let files = ProjectFiles::open(files.into_source()).unwrap();
    let odds: Vec<&str> = files.entries(FileRole::Odd).map(|e| e.path.as_str()).collect();
    assert_eq!(odds, ["odd/a.odd"]);
    let css = files.layout().by_path(&path("css/a.css")).unwrap();
    assert_eq!(css.role, FileRole::Css);
    assert_eq!(css.hash, Some(ContentHash::of(b"p {}")));
    assert!(files.contains(&path("odd/a.odd")));
    assert!(!files.contains(&path("odd/b.odd")));
    assert_eq!(files.read(&path("odd/a.odd")).unwrap(), b"<schemaSpec/>");
    assert_eq!(files.read_text(&path("css/a.css")).unwrap(), "p {}");
}

#[test]
fn a_path_outside_the_layout_is_not_in_layout() {
    let files = ProjectFiles::open(ProjectBuilder::new().into_source()).unwrap();
    match files.read(&path("odd/a.odd")) {
        Err(ProjectFilesError::NotInLayout { path: p }) => assert_eq!(p, path("odd/a.odd")),
        other => panic!("expected NotInLayout, got {other:?}"),
    }
}

#[test]
fn a_listed_file_the_source_lacks_fails_naming_its_path() {
    let source = Stored::default().with_layout(layout(&[("a.xml", FileRole::Edition, "<TEI/>")]));
    let files = ProjectFiles::open(Box::new(source)).unwrap();
    match files.read(&path("a.xml")) {
        Err(ProjectFilesError::Read { path: p, source: PortError::NotFound { path: named } }) => {
            assert_eq!(p, path("a.xml"));
            assert_eq!(named, Some(path("a.xml")));
        }
        other => panic!("expected Read(NotFound), got {other:?}"),
    }
}

#[test]
fn a_missing_layout_is_layout_unreadable() {
    assert!(matches!(
        ProjectFiles::open(Box::new(Stored::default())).unwrap_err(),
        ProjectFilesError::LayoutUnreadable(PortError::NotFound { .. })
    ));
}

/// A source whose layout is a byte that is not UTF-8.
struct Latin1Layout;

impl FileSource for Latin1Layout {
    fn layout(&self) -> Result<Vec<u8>, PortError> {
        Ok(vec![0xFC])
    }

    fn configuration(&self) -> Result<Vec<u8>, PortError> {
        Err(PortError::NotFound { path: None })
    }

    fn file(&self, path: &LogicalPath) -> Result<Vec<u8>, PortError> {
        Err(PortError::NotFound { path: Some(path.clone()) })
    }
}

#[test]
fn a_layout_that_is_not_utf8_is_layout_unreadable() {
    assert!(matches!(
        ProjectFiles::open(Box::new(Latin1Layout)).unwrap_err(),
        ProjectFilesError::LayoutNotUtf8
    ));
}

#[test]
fn a_file_is_read_by_its_logical_path_with_spaces_and_umlauts() {
    let source = Stored::default()
        .with_layout(layout(&[("Briefe/Brief an Müller.xml", FileRole::Edition, "<TEI/>")]))
        .with("Briefe/Brief an Müller.xml", "<TEI/>");
    let files = ProjectFiles::open(Box::new(source)).unwrap();
    assert_eq!(files.read_text(&path("Briefe/Brief an Müller.xml")).unwrap(), "<TEI/>");
}

#[tracing_test::traced_test]
#[test]
fn an_entry_whose_bytes_changed_loads_and_a_warning_names_it() {
    let source = Stored::default()
        .with_layout(layout(&[("odd/a.odd", FileRole::Odd, "as listed")]))
        .with("odd/a.odd", "as edited");
    let files = ProjectFiles::open(Box::new(source)).unwrap();

    assert_eq!(files.read(&path("odd/a.odd")).unwrap(), b"as edited");

    let expected = ContentHash::of(b"as listed").to_string();
    let actual = ContentHash::of(b"as edited").to_string();
    logs_assert(|lines: &[&str]| {
        let warned: Vec<_> = lines
            .iter()
            .filter(|l| l.contains("WARN") && l.contains("differs from the hash"))
            .collect();
        match warned.as_slice() {
            [line] if line.contains("odd/a.odd") && line.contains(&expected) && line.contains(&actual) => Ok(()),
            other => Err(format!("expected one warning naming the path and both hashes, got {other:?}")),
        }
    });
}

#[test]
fn a_listed_file_the_source_cannot_serve_fails_naming_its_path() {
    let mut source = Stored::default()
        .with_layout(layout(&[("a.xml", FileRole::Edition, "a")]))
        .with("a.xml", "a");
    source.unavailable.push("a.xml".to_string());
    let files = ProjectFiles::open(Box::new(source)).unwrap();
    assert!(matches!(
        files.read(&path("a.xml")),
        Err(ProjectFilesError::Read {
            path: p,
            source: PortError::Unavailable { .. },
        }) if p == path("a.xml")
    ));
}
