//! `media`'s adapter of DaTEI's port: the projects whose current generation holds `datei.toml`,
//! and for one of them a file source pinned to the generation its Ready token names when the
//! source is made. The source maps each Logical path to its Stored name through the generation's
//! `file-manifest.json`, which the VRE bridge writes; DaTEI reads neither (`media/CONTEXT.md`,
//! `LiveDateiFiles`). `subscribe` runs `shared_stand_in::ReadyTokenPoll` (through `LazyPoll`) over
//! the subtree and announces each project whose token appeared, changed or went; the poll ends when
//! the adapter is dropped.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use datei_ports::{ChangeListener, DateiFiles, FileSource, LogicalPath, PortError, Shortcode};
use serde::Deserialize;
use shared_names::is_file_name;
use shared_stand_in::{generation_dir, known_projects, EntryKind, LazyPoll, FILE_MANIFEST, RIGHTS_RECORD_FILE};

use crate::{check_generation, project_token, read_below, Read};

/// DaTEI's configuration in a generation; a project is DaTEI's exactly when its current
/// generation holds it.
const CONFIGURATION: &str = "datei.toml";
const LAYOUT: &str = "file-layout.xml";
/// The names the bridge writes into a generation beside a project's files, which no Stored name
/// may take.
const RESERVED: [&str; 4] = [FILE_MANIFEST, CONFIGURATION, LAYOUT, RIGHTS_RECORD_FILE];

/// `media`'s adapter for DaTEI's port over the stand-in subtree at its root. It holds nothing
/// between calls but the root and, once subscribed, its poll; a [`FileSource`] holds its generation
/// and manifest.
pub struct LiveDateiFiles {
    root: PathBuf,
    poll: LazyPoll,
}

impl LiveDateiFiles {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            poll: LazyPoll::new("media-ready-token-poll", root.clone()),
            root,
        }
    }

    /// Poll the tokens every `interval` once subscribed instead of every
    /// [`shared_stand_in::DEFAULT_POLL_INTERVAL`]; the poll takes no less than 10 ms.
    #[must_use]
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll = self.poll.with_interval(interval);
        self
    }
}

impl DateiFiles for LiveDateiFiles {
    /// A root that does not exist lists none. A project whose token cannot be read, whose token
    /// names no real directory (as `project` checks), or whose generation's `datei.toml` cannot be
    /// looked at is left out and logged.
    #[tracing::instrument(skip(self), fields(otel.kind = "internal"))]
    fn projects(&self) -> Result<Vec<Shortcode>, PortError> {
        let known = match known_projects(&self.root) {
            Ok(known) => known,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(PortError::unavailable(None, crate::with_path(&self.root, error))),
        };
        let mut projects = Vec::new();
        for name in known {
            let Ok(shortcode) = name.parse::<Shortcode>() else {
                continue;
            };
            let generation = match generation_of(&self.root, &shortcode) {
                Ok(Some(generation)) => generation,
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!(
                        project_id = shortcode.as_str(),
                        %error,
                        "a project's Ready token cannot be read: it is not listed for DaTEI"
                    );
                    continue;
                }
            };
            if let Err(error) = check_generation(&generation) {
                tracing::warn!(
                    project_id = shortcode.as_str(),
                    %error,
                    "a project's Ready token names no generation directory: it is not listed for DaTEI"
                );
                continue;
            }
            let configuration = generation.join(CONFIGURATION);
            match crate::entry(&configuration) {
                Ok(Some(EntryKind::File)) => projects.push(shortcode),
                Ok(_) => {}
                Err(error) => tracing::warn!(
                    project_id = shortcode.as_str(),
                    error = %crate::with_path(&configuration, error),
                    "a project's datei.toml cannot be looked at: it is not listed for DaTEI"
                ),
            }
        }
        Ok(projects)
    }

    #[tracing::instrument(skip(self, shortcode), fields(otel.kind = "internal", project_id = shortcode.as_str()))]
    fn project(&self, shortcode: &Shortcode) -> Result<Box<dyn FileSource>, PortError> {
        let generation = generation_of(&self.root, shortcode)
            .map_err(|error| PortError::unavailable(None, error))?
            .ok_or_else(|| PortError::UnknownProject { shortcode: shortcode.clone() })?;
        check_generation(&generation).map_err(|error| PortError::unavailable(None, error))?;
        let manifest = match read_below(&generation, FILE_MANIFEST) {
            Read::Bytes(bytes) => Manifest::parse(&bytes).map_err(|error| PortError::unavailable(None, error))?,
            Read::Absent => return Err(PortError::unavailable(None, ManifestError::Missing)),
            Read::Failed(error) => return Err(PortError::unavailable(None, error)),
        };
        Ok(Box::new(PinnedSource { generation, manifest }))
    }

    /// The first call reads every token before it returns, and dropping the adapter waits for the
    /// round in flight: call either off an async runtime's worker threads. A directory name that is
    /// no shortcode is never announced, as `projects()` never lists it.
    fn subscribe(&self, listener: Arc<dyn ChangeListener>) {
        let callback: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |name: &str| {
            if let Ok(shortcode) = name.parse::<Shortcode>() {
                listener.changed(&shortcode);
            }
        });
        self.poll.subscribe(callback);
    }
}

/// The directory of the generation `shortcode`'s Ready token names; `None` without a token.
fn generation_of(root: &Path, shortcode: &Shortcode) -> Result<Option<PathBuf>, std::io::Error> {
    let Some(token) = project_token(root, shortcode.as_str())? else {
        return Ok(None);
    };
    Ok(generation_dir(root, shortcode.as_str(), &token.provenance.generation))
}

/// One project's files, from the generation resolved when it was made.
struct PinnedSource {
    generation: PathBuf,
    manifest: Manifest,
}

impl PinnedSource {
    /// The project's own document `name`: missing is `NotFound` with no path.
    fn document(&self, name: &str) -> Result<Vec<u8>, PortError> {
        match read_below(&self.generation, name) {
            Read::Bytes(bytes) => Ok(bytes),
            Read::Absent => Err(PortError::NotFound { path: None }),
            Read::Failed(error) => Err(PortError::unavailable(None, error)),
        }
    }
}

impl FileSource for PinnedSource {
    fn layout(&self) -> Result<Vec<u8>, PortError> {
        self.document(LAYOUT)
    }

    fn configuration(&self) -> Result<Vec<u8>, PortError> {
        self.document(CONFIGURATION)
    }

    /// A path the manifest does not hold, or a Stored name with no regular file, is `NotFound`;
    /// a path the manifest gives an IIIF URL for is `Unavailable`, as no file stands behind it.
    fn file(&self, path: &LogicalPath) -> Result<Vec<u8>, PortError> {
        let not_found = || PortError::NotFound { path: Some(path.clone()) };
        match self.manifest.0.get(path) {
            None => Err(not_found()),
            Some(Target::Iiif) => Err(PortError::unavailable(
                Some(path.clone()),
                ManifestError::Iiif(path.as_str().to_owned()),
            )),
            Some(Target::Stored(name)) => match read_below(&self.generation, name) {
                Read::Bytes(bytes) => Ok(bytes),
                Read::Absent => Err(not_found()),
                Read::Failed(error) => Err(PortError::unavailable(Some(path.clone()), error)),
            },
        }
    }
}

/// What the manifest gives for a Logical path.
#[derive(Debug)]
enum Target {
    /// The Stored name of a file in the generation, checked by [`is_file_name`].
    Stored(String),
    /// An image, served by its IIIF server: no file in the generation.
    Iiif,
}

/// A generation's file manifest: each Logical path once, to its target.
#[derive(Debug)]
struct Manifest(BTreeMap<LogicalPath, Target>);

/// Read first, so a manifest of another format or version is refused as that, whatever its
/// entries.
#[derive(Deserialize)]
struct Head {
    format: Option<String>,
    version: Option<u64>,
}

#[derive(Deserialize)]
struct RawManifest {
    files: Vec<RawEntry>,
}

#[derive(Deserialize)]
struct RawEntry {
    key: String,
    iri: Option<String>,
    stored: Option<String>,
    iiif: Option<String>,
}

impl Manifest {
    /// The manifest `bytes` hold: `{"format":"file-manifest","version":1,"files":[…]}`, each entry
    /// `{"key"}` with exactly one of `"stored"` and `"iiif"`, and with `"iri"` unless it is a
    /// shipped input, which is `"stored"`. Two keys may share a Stored name only when both name the
    /// same IRI: the bridge downloads such a resource once. An entry without IRI shares its Stored
    /// name with none.
    fn parse(bytes: &[u8]) -> Result<Self, ManifestError> {
        let head: Head = serde_json::from_slice(bytes).map_err(|_| ManifestError::Unparseable)?;
        if head.format.as_deref() != Some("file-manifest") || head.version != Some(1) {
            return Err(ManifestError::Format);
        }
        let raw: RawManifest = serde_json::from_slice(bytes).map_err(|_| ManifestError::Unparseable)?;
        let mut entries = BTreeMap::new();
        // Compared in ASCII lower case, as the bridge does: a case-insensitive file system maps
        // two spellings onto one file.
        let mut stored_by: BTreeMap<String, Option<&str>> = BTreeMap::new();
        for entry in &raw.files {
            let key = LogicalPath::new(&entry.key).map_err(|_| ManifestError::Key(entry.key.clone()))?;
            let target = match (&entry.stored, &entry.iiif) {
                (Some(name), None) => {
                    let reserved = RESERVED.iter().any(|reserved| name.eq_ignore_ascii_case(reserved));
                    if !is_file_name(name) || reserved {
                        return Err(ManifestError::StoredName(entry.key.clone()));
                    }
                    let iri = entry.iri.as_deref();
                    match stored_by.insert(name.to_ascii_lowercase(), iri) {
                        Some(other) if other.is_none() || other != iri => {
                            return Err(ManifestError::DuplicateStored(entry.key.clone()))
                        }
                        _ => {}
                    }
                    Target::Stored(name.clone())
                }
                (None, Some(_)) if entry.iri.is_some() => Target::Iiif,
                _ => return Err(ManifestError::Target(entry.key.clone())),
            };
            if entries.insert(key, target).is_some() {
                return Err(ManifestError::DuplicateKey(entry.key.clone()));
            }
        }
        Ok(Self(entries))
    }
}

/// Why a generation's manifest refuses its project, or one of its paths. A key is quoted with
/// `{:?}`; a Stored name is never quoted.
#[derive(Debug, PartialEq, Eq)]
enum ManifestError {
    Missing,
    Unparseable,
    Format,
    Key(String),
    Target(String),
    StoredName(String),
    DuplicateKey(String),
    DuplicateStored(String),
    Iiif(String),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => write!(f, "the generation holds no {FILE_MANIFEST}"),
            Self::Unparseable => write!(f, "{FILE_MANIFEST} is not a JSON object of the manifest's shape"),
            Self::Format => write!(f, "{FILE_MANIFEST} is not of the format `file-manifest`, version 1"),
            Self::Key(key) => write!(f, "{FILE_MANIFEST}: the key {key:?} is no logical path"),
            Self::Target(key) => write!(
                f,
                "{FILE_MANIFEST}: the key {key:?} needs exactly one of `stored` and `iiif`, and an `iri` beside `iiif`"
            ),
            Self::StoredName(key) => write!(
                f,
                "{FILE_MANIFEST}: the stored name of the key {key:?} is not a name a generation's file may have"
            ),
            Self::DuplicateKey(key) => write!(f, "{FILE_MANIFEST}: the key {key:?} is given twice"),
            Self::DuplicateStored(key) => {
                write!(
                    f,
                    "{FILE_MANIFEST}: the key {key:?} takes a stored name a key of another resource or input has"
                )
            }
            Self::Iiif(key) => write!(f, "{FILE_MANIFEST}: the key {key:?} is an image (IIIF), not a file"),
        }
    }
}

impl std::error::Error for ManifestError {}

#[cfg(test)]
#[path = "datei_tests.rs"]
mod datei_tests;
