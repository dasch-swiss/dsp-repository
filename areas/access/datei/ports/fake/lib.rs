//! Test doubles for DaTEI's ports, and the contract every [`DateiFiles`] adapter must pass.
//!
//! `testonly`: [`FakeDateiFiles`] serves projects held in memory, keyed by logical path, and can
//! answer a file with [`PortError::NotFound`], [`PortError::Unavailable`] or a panic. Replacing a
//! project's files after a [`FileSource`] was created leaves that source serving what it pinned, as
//! a new generation does in `media`. Nothing is announced until a test calls
//! [`FakeDateiFiles::announce`]. [`FakeProjectNames`] answers names from a map. Std only, like
//! `datei_ports`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::{fmt, io};

use datei_ports::{ChangeListener, DateiFiles, FileSource, LogicalPath, PortError, ProjectNames, Shortcode};

pub mod contract;

/// How the fake answers one file, or one of the project's own documents.
#[derive(Debug, Clone)]
pub enum FakeFile {
    Bytes(Vec<u8>),
    /// Answered with [`PortError::Unavailable`] carrying this message as its source.
    Unavailable(String),
    /// The call panics, as an adapter with a bug would.
    Panic,
}

/// One project's files as one generation holds them.
#[derive(Debug, Clone, Default)]
pub struct FakeProject {
    layout: Option<FakeFile>,
    configuration: Option<FakeFile>,
    files: BTreeMap<LogicalPath, FakeFile>,
}

impl FakeProject {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_layout(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.layout = Some(FakeFile::Bytes(bytes.into()));
        self
    }

    #[must_use]
    pub fn with_configuration(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.configuration = Some(FakeFile::Bytes(bytes.into()));
        self
    }

    /// Answers `layout()` as `answer` says, for a failing layout.
    #[must_use]
    pub fn with_layout_answer(mut self, answer: FakeFile) -> Self {
        self.layout = Some(answer);
        self
    }

    /// Answers `configuration()` as `answer` says, for a failing configuration.
    #[must_use]
    pub fn with_configuration_answer(mut self, answer: FakeFile) -> Self {
        self.configuration = Some(answer);
        self
    }

    #[must_use]
    pub fn with_file(self, path: &LogicalPath, bytes: impl Into<Vec<u8>>) -> Self {
        self.with_answer(path, FakeFile::Bytes(bytes.into()))
    }

    /// Answers `file(path)` as `answer` says.
    #[must_use]
    pub fn with_answer(mut self, path: &LogicalPath, answer: FakeFile) -> Self {
        self.files.insert(path.clone(), answer);
        self
    }

    /// Adds or replaces one file in place, for a builder that writes a project file by file.
    pub fn insert(&mut self, path: LogicalPath, answer: FakeFile) {
        self.files.insert(path, answer);
    }

    /// Sets the layout in place.
    pub fn set_layout(&mut self, bytes: impl Into<Vec<u8>>) {
        self.layout = Some(FakeFile::Bytes(bytes.into()));
    }

    /// Sets the configuration in place.
    pub fn set_configuration(&mut self, bytes: impl Into<Vec<u8>>) {
        self.configuration = Some(FakeFile::Bytes(bytes.into()));
    }
}

/// [`DateiFiles`] over projects held in memory. A project is listed when it has a configuration.
#[derive(Debug, Default)]
pub struct FakeDateiFiles {
    projects: Mutex<BTreeMap<Shortcode, Arc<FakeProject>>>,
    listeners: Listeners,
}

#[derive(Default)]
struct Listeners(Mutex<Vec<Arc<dyn ChangeListener>>>);

impl fmt::Debug for Listeners {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.0.lock().unwrap_or_else(PoisonError::into_inner).len();
        write!(f, "Listeners({count})")
    }
}

impl FakeDateiFiles {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes `project` the current files of `shortcode`, replacing any before. A [`FileSource`]
    /// created earlier keeps serving the files it pinned.
    pub fn put(&self, shortcode: Shortcode, project: FakeProject) {
        self.lock().insert(shortcode, Arc::new(project));
    }

    /// Removes the project, as if it had no current generation.
    pub fn remove(&self, shortcode: &Shortcode) {
        self.lock().remove(shortcode);
    }

    /// Tells every subscribed listener that `shortcode` changed, on the caller's thread.
    pub fn announce(&self, shortcode: &Shortcode) {
        let listeners = self.listeners.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
        for listener in listeners {
            listener.changed(shortcode);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<Shortcode, Arc<FakeProject>>> {
        self.projects.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl DateiFiles for FakeDateiFiles {
    fn projects(&self) -> Result<Vec<Shortcode>, PortError> {
        Ok(self
            .lock()
            .iter()
            .filter(|(_, project)| project.configuration.is_some())
            .map(|(shortcode, _)| shortcode.clone())
            .collect())
    }

    fn project(&self, shortcode: &Shortcode) -> Result<Box<dyn FileSource>, PortError> {
        let pinned = self
            .lock()
            .get(shortcode)
            .cloned()
            .ok_or_else(|| PortError::UnknownProject { shortcode: shortcode.clone() })?;
        Ok(Box::new(FakeSource(pinned)))
    }

    fn subscribe(&self, listener: Arc<dyn ChangeListener>) {
        self.listeners.0.lock().unwrap_or_else(PoisonError::into_inner).push(listener);
    }
}

/// Wraps a port and drops every listener it is given, so a DaTEI activation over it returns once
/// start-up is done instead of following until the shutdown.
pub struct Unannounced(pub Arc<dyn DateiFiles>);

impl DateiFiles for Unannounced {
    fn projects(&self) -> Result<Vec<Shortcode>, PortError> {
        self.0.projects()
    }

    fn project(&self, shortcode: &Shortcode) -> Result<Box<dyn FileSource>, PortError> {
        self.0.project(shortcode)
    }
}

/// One project's files, pinned when [`FakeDateiFiles::project`] made it.
struct FakeSource(Arc<FakeProject>);

fn answer(path: Option<&LogicalPath>, file: Option<&FakeFile>) -> Result<Vec<u8>, PortError> {
    match file {
        None => Err(PortError::NotFound { path: path.cloned() }),
        Some(FakeFile::Bytes(bytes)) => Ok(bytes.clone()),
        Some(FakeFile::Unavailable(message)) => {
            Err(PortError::unavailable(path.cloned(), io::Error::other(message.clone())))
        }
        Some(FakeFile::Panic) => panic!("the fake port panics on {path:?}, as asked"),
    }
}

impl FileSource for FakeSource {
    fn layout(&self) -> Result<Vec<u8>, PortError> {
        answer(None, self.0.layout.as_ref())
    }

    fn configuration(&self) -> Result<Vec<u8>, PortError> {
        answer(None, self.0.configuration.as_ref())
    }

    fn file(&self, path: &LogicalPath) -> Result<Vec<u8>, PortError> {
        answer(Some(path), self.0.files.get(path))
    }
}

/// [`ProjectNames`] answered from a map.
#[derive(Debug, Default, Clone)]
pub struct FakeProjectNames(BTreeMap<Shortcode, String>);

impl FakeProjectNames {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with(mut self, shortcode: Shortcode, name: impl Into<String>) -> Self {
        self.0.insert(shortcode, name.into());
        self
    }
}

impl ProjectNames for FakeProjectNames {
    fn name(&self, shortcode: &Shortcode) -> Option<String> {
        self.0.get(shortcode).cloned()
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    use super::*;

    fn sc(s: &str) -> Shortcode {
        s.parse().unwrap()
    }

    fn path(s: &str) -> LogicalPath {
        LogicalPath::new(s).unwrap()
    }

    #[test]
    fn test_the_fake_passes_the_contract() {
        let mut harness = contract::tests::FakeHarness::default();

        let failures = contract::check(&mut harness);

        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn test_unavailable_file_answers_unavailable_with_its_path() {
        let files = FakeDateiFiles::new();
        let p = path("tei/a.xml");
        files.put(
            sc("083C"),
            FakeProject::new().with_answer(&p, FakeFile::Unavailable("disk".into())),
        );

        let error = files.project(&sc("083C")).unwrap().file(&p).unwrap_err();

        assert!(
            matches!(error, PortError::Unavailable { path: Some(ref got), .. } if *got == p),
            "{error:?}"
        );
    }

    #[test]
    fn test_panicking_file_panics() {
        let files = FakeDateiFiles::new();
        let p = path("tei/a.xml");
        files.put(sc("083C"), FakeProject::new().with_answer(&p, FakeFile::Panic));
        let source = files.project(&sc("083C")).unwrap();

        let outcome = catch_unwind(AssertUnwindSafe(|| source.file(&p)));

        assert!(outcome.is_err());
    }

    #[test]
    fn test_project_without_configuration_is_not_listed() {
        let files = FakeDateiFiles::new();
        files.put(sc("083C"), FakeProject::new().with_layout("<x/>"));

        assert_eq!(files.projects().unwrap(), Vec::<Shortcode>::new());
    }

    #[derive(Default)]
    struct Recording(Mutex<Vec<Shortcode>>);

    impl ChangeListener for Recording {
        fn changed(&self, shortcode: &Shortcode) {
            self.0.lock().unwrap().push(shortcode.clone());
        }
    }

    /// Catches a fake that drops its listeners, which would let DaTEI's tests of announcements
    /// pass without one arriving.
    #[test]
    fn test_announce_reaches_every_subscribed_listener() {
        let files = FakeDateiFiles::new();
        let (first, second) = (Arc::new(Recording::default()), Arc::new(Recording::default()));
        files.subscribe(first.clone());
        files.subscribe(second.clone());

        files.announce(&sc("0803"));
        files.announce(&sc("083C"));

        assert_eq!(*first.0.lock().unwrap(), [sc("0803"), sc("083C")]);
        assert_eq!(*second.0.lock().unwrap(), [sc("0803"), sc("083C")]);
    }

    #[test]
    fn test_names_answer_from_the_map_and_none_otherwise() {
        let names = FakeProjectNames::new().with(sc("083C"), "Gottfried Keller");

        assert_eq!(names.name(&sc("083C")).as_deref(), Some("Gottfried Keller"));
        assert_eq!(names.name(&sc("086A")), None);
    }
}
