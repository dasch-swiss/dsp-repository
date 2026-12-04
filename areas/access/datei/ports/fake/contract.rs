//! What every [`DateiFiles`] adapter must do, checked through a [`Harness`] the adapter's tests
//! implement.
//!
//! [`check`] publishes projects through the harness and reads them back through the port:
//! `projects()`, `project()` for a known and an unknown shortcode, `layout()`, `configuration()`,
//! `file()`, *not found* distinct from *unavailable*, and a [`FileSource`] that keeps serving what
//! it pinned after the project's files are replaced. It returns every failure, named; an empty
//! list is a pass.

use datei_ports::{DateiFiles, FileSource, LogicalPath, PortError, ProjectNames, Shortcode};

/// One generation of a project's files, as the contract publishes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generation {
    pub layout: Vec<u8>,
    /// `None`: the generation holds no `datei.toml`, so the project has no DaTEI pages.
    pub configuration: Option<Vec<u8>>,
    pub files: Vec<(LogicalPath, Vec<u8>)>,
}

/// The adapter under test and a way to put files behind it.
pub trait Harness {
    /// The adapter, reading what [`Harness::publish`] put behind it.
    fn files(&self) -> &dyn DateiFiles;

    /// Makes `generation` the current files of `shortcode`, as a refresh does.
    fn publish(&mut self, shortcode: &Shortcode, generation: &Generation);

    /// Makes the file at `path` of `shortcode`'s current generation unreadable, so the adapter
    /// must answer [`PortError::Unavailable`]. `false`: the harness cannot, and that check is
    /// skipped.
    fn make_unavailable(&mut self, _shortcode: &Shortcode, _path: &LogicalPath) -> bool {
        false
    }
}

fn sc(s: &str) -> Shortcode {
    s.parse().expect("a contract shortcode")
}

fn path(s: &str) -> LogicalPath {
    LogicalPath::new(s).expect("a contract logical path")
}

/// The project the contract publishes first, with logical paths a stored-name rule would refuse.
#[must_use]
pub fn first_generation() -> Generation {
    Generation {
        layout: b"<listBibl type=\"file-layout\"/>".to_vec(),
        configuration: Some(b"[project]\nid = \"contract\"\n".to_vec()),
        files: vec![
            (path("tei/Brief an Ida.xml"), b"<TEI>first</TEI>".to_vec()),
            (path("datei.toml"), b"an edition file, not the configuration".to_vec()),
            (path("file-layout.xml"), b"an edition file, not the layout".to_vec()),
        ],
    }
}

/// Runs every check and returns the failures.
pub fn check(harness: &mut dyn Harness) -> Vec<String> {
    let mut failures = Vec::new();
    let listed = sc("083C");
    let unlisted = sc("086A");
    let unknown = sc("0FFF");
    // Published after `listed` and sorting before it, so an unsorted listing shows.
    let second = sc("0801");
    let first = first_generation();
    harness.publish(&listed, &first);
    harness.publish(&unlisted, &Generation { configuration: None, ..first.clone() });
    harness.publish(&second, &first);

    match harness.files().projects() {
        Ok(projects) if projects == [second.clone(), listed.clone()] => {}
        other => failures.push(format!("projects() lists the projects with a configuration, sorted: {other:?}")),
    }
    match harness.files().project(&unknown) {
        Err(PortError::UnknownProject { shortcode }) if shortcode == unknown => {}
        Err(other) => failures.push(format!("project(unknown) is UnknownProject: {other:?}")),
        Ok(_) => failures.push("project(unknown) is UnknownProject: got a source".to_string()),
    }
    match harness.files().project(&unlisted) {
        Ok(source) => match source.configuration() {
            Err(PortError::NotFound { path: None }) => {}
            other => failures.push(format!("configuration() of a generation without one is NotFound: {other:?}")),
        },
        Err(error) => failures.push(format!("project() of a generation without a configuration: {error:?}")),
    }

    let source = match harness.files().project(&listed) {
        Ok(source) => source,
        Err(error) => {
            failures.push(format!("project(listed) serves a source: {error:?}"));
            return failures;
        }
    };
    serves(&*source, &first, "the source", &mut failures);
    let missing = path("tei/missing.xml");
    match source.file(&missing) {
        Err(PortError::NotFound { path: Some(got) }) if got == missing => {}
        other => failures.push(format!("file(missing) is NotFound naming the path: {other:?}")),
    }

    let second = Generation {
        layout: b"<listBibl type=\"file-layout\" n=\"2\"/>".to_vec(),
        configuration: Some(b"[project]\nid = \"second\"\n".to_vec()),
        files: vec![(path("tei/Brief an Ida.xml"), b"<TEI>second</TEI>".to_vec())],
    };
    harness.publish(&listed, &second);
    serves(&*source, &first, "a source created before the refresh", &mut failures);
    match harness.files().project(&listed) {
        Ok(fresh) => serves(&*fresh, &second, "a source created after the refresh", &mut failures),
        Err(error) => failures.push(format!("project() after a refresh: {error:?}")),
    }

    let broken = path("tei/Brief an Ida.xml");
    if harness.make_unavailable(&listed, &broken) {
        let fresh = harness.files().project(&listed);
        match fresh.map(|source| source.file(&broken)) {
            Ok(Err(PortError::Unavailable { path: Some(got), .. })) if got == broken => {}
            other => failures.push(format!("an unreadable file is Unavailable naming the path: {other:?}")),
        }
    }
    failures
}

/// What every [`ProjectNames`] adapter must do: `named` answers `name`, and `unnamed`, a shortcode
/// the answering side holds nothing for, answers `None`. Returns the failures.
pub fn check_names(names: &dyn ProjectNames, named: &Shortcode, name: &str, unnamed: &Shortcode) -> Vec<String> {
    let mut failures = Vec::new();
    match names.name(named) {
        Some(got) if got == name => {}
        other => failures.push(format!("name({named}) is {name:?}: {other:?}")),
    }
    if let Some(got) = names.name(unnamed) {
        failures.push(format!("name({unnamed}) is None: {got:?}"));
    }
    failures
}

fn serves(source: &dyn FileSource, generation: &Generation, what: &str, failures: &mut Vec<String>) {
    if source.layout().ok().as_ref() != Some(&generation.layout) {
        failures.push(format!("{what} serves the layout it pinned"));
    }
    if source.configuration().ok() != generation.configuration {
        failures.push(format!("{what} serves the configuration it pinned"));
    }
    for (path, bytes) in &generation.files {
        if source.file(path).ok().as_ref() != Some(bytes) {
            failures.push(format!("{what} serves {:?} as pinned", path.as_str()));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{FakeDateiFiles, FakeFile, FakeProject, FakeProjectNames};

    #[test]
    fn test_the_fake_names_pass_the_name_contract() {
        let names = FakeProjectNames::new().with(sc("083C"), "Gottfried Keller");

        assert_eq!(
            check_names(&names, &sc("083C"), "Gottfried Keller", &sc("086A")),
            Vec::<String>::new()
        );
        assert_eq!(check_names(&names, &sc("086A"), "Gottfried Keller", &sc("083C")).len(), 2);
    }

    /// The contract's harness over [`FakeDateiFiles`].
    #[derive(Default)]
    pub(crate) struct FakeHarness {
        files: FakeDateiFiles,
        current: std::collections::BTreeMap<Shortcode, FakeProject>,
    }

    impl Harness for FakeHarness {
        fn files(&self) -> &dyn DateiFiles {
            &self.files
        }

        fn publish(&mut self, shortcode: &Shortcode, generation: &Generation) {
            let mut project = FakeProject::new().with_layout(generation.layout.clone());
            if let Some(configuration) = &generation.configuration {
                project.set_configuration(configuration.clone());
            }
            for (path, bytes) in &generation.files {
                project.insert(path.clone(), FakeFile::Bytes(bytes.clone()));
            }
            self.current.insert(shortcode.clone(), project.clone());
            self.files.put(shortcode.clone(), project);
        }

        fn make_unavailable(&mut self, shortcode: &Shortcode, path: &LogicalPath) -> bool {
            let project = self.current.get_mut(shortcode).expect("published first");
            project.insert(path.clone(), FakeFile::Unavailable("injected".to_string()));
            self.files.put(shortcode.clone(), project.clone());
            true
        }
    }
}
