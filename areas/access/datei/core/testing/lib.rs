//! `testonly`: writes a project's files into `datei_ports_fake`, with the file layout made from
//! them, for tests that read a project through `ProjectFiles`.

use datei_core::files::{ContentHash, FileLayout, FileRole, LayoutEntry, LayoutError, LogicalPath};
use datei_ports::{DateiFiles, FileSource, Shortcode};
use datei_ports_fake::{FakeDateiFiles, FakeFile, FakeProject};

pub mod engine_source;

/// A project built file by file. Each file's hash goes into the layout, as the Configurator
/// (dsp-incubator) writes it.
#[derive(Debug, Default)]
pub struct ProjectBuilder {
    layout: FileLayout,
    project: FakeProject,
}

impl ProjectBuilder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `bytes` at `path` with `role`. A path the layout already lists, or one equal to it
    /// ignoring ASCII case, is refused.
    pub fn insert(&mut self, path: LogicalPath, role: FileRole, bytes: Vec<u8>) -> Result<(), LayoutError> {
        self.layout.insert(LayoutEntry {
            path: path.clone(),
            role,
            hash: Some(ContentHash::of(&bytes)),
        })?;
        self.project.insert(path, FakeFile::Bytes(bytes));
        Ok(())
    }

    /// Sets the project's configuration (`datei.toml`).
    pub fn configuration(&mut self, bytes: impl Into<Vec<u8>>) {
        self.project.set_configuration(bytes);
    }

    /// The project as the fake port holds it, its layout written from the entries.
    #[must_use]
    pub fn build(mut self) -> FakeProject {
        self.project.set_layout(self.layout.to_tei().into_bytes());
        self.project
    }

    /// A source over the project, as `DateiFiles::project` hands one out.
    #[must_use]
    pub fn into_source(self) -> Box<dyn FileSource> {
        let shortcode: Shortcode = "0000".parse().expect("a valid shortcode");
        let files = FakeDateiFiles::new();
        files.put(shortcode.clone(), self.build());
        files.project(&shortcode).expect("the project was just put")
    }
}

#[cfg(test)]
mod tests {
    use datei_core::files::ProjectFiles;

    use super::*;

    #[test]
    fn test_a_built_project_reads_back_through_project_files() {
        let path = LogicalPath::new("tei/a.xml").unwrap();
        let mut builder = ProjectBuilder::new();
        builder.insert(path.clone(), FileRole::Edition, b"<TEI/>".to_vec()).unwrap();

        let files = ProjectFiles::open(builder.into_source()).unwrap();

        assert_eq!(files.read(&path).unwrap(), b"<TEI/>");
    }

    #[test]
    fn test_a_path_listed_twice_is_refused() {
        let path = LogicalPath::new("tei/a.xml").unwrap();
        let mut builder = ProjectBuilder::new();
        builder.insert(path.clone(), FileRole::Edition, Vec::new()).unwrap();

        assert!(builder.insert(path, FileRole::Edition, Vec::new()).is_err());
    }
}
