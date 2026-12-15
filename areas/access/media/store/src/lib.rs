//! The Access Area's `media` capability at its minimum: [`LiveDepositedFiles`] serves CPE's bytes
//! port, [`DepositedFiles`] (ADR-0012), from the `media` stand-in subtree, re-read on every call,
//! and [`LiveDateiFiles`] serves DaTEI's, `datei_ports::DateiFiles`, from the same subtree.
//!
//! The subtree stands in for the Access bucket, and its only writer is the VRE bridge. A project is
//! known exactly when its Ready token exists, `<root>/<shortcode>/.ready`, read through
//! `shared_stand_in`; its files are those of the generation the token names,
//! `<root>/<shortcode>/<generation>/<name>`, and nothing outside that generation is served, the
//! token included. A project without a token is `UnknownProject`. A token that cannot be read or
//! parsed, or one naming a generation that is not a real directory, is `Unavailable`, never
//! `UnknownProject`: a broken project is not a removed one. The port's provenance of a project is
//! its token's.
//!
//! The adapter serves every file it holds and refuses none for want of a right: in the target each
//! file comes with its rights attached and the reader decides at request time with the shared
//! decision function (ADR-0012, ADR-0013). Not yet in code: rights on the port. The stand-in holds
//! public files only, and until an authorisation mechanism exists the reader decides as the
//! anonymous consumer.
//!
//! The composition root constructs the adapters over the directory `MEDIA_DATA_DIR` names, once, at
//! start: an edit to it reaches a reader only on a restart. `LiveDateiFiles` announces each project
//! whose token appeared, changed or went on DaTEI's port, from a Ready-token poll of its own;
//! `LiveDepositedFiles` announces nothing, as CPE's bytes port has no subscription and CPE learns
//! of a change from `sync`. Nothing here writes to the subtree or watches it with file-system
//! notifications: it may be NFS.

use std::path::{Path, PathBuf};
use std::{fs, io};

use cpe_ports::{DepositedFiles, FilesError, Provenance};
use shared_names::{is_file_name, is_shortcode};
use shared_stand_in::{generation_dir, read_token, ReadyToken, TokenError, TOKEN_FILE};

mod datei;

pub use datei::LiveDateiFiles;
pub use shared_stand_in::DEFAULT_POLL_INTERVAL;

/// `media`'s adapter for CPE's bytes port: `<root>/<shortcode>/<generation>/<name>`, the generation
/// the project's Ready token names, read whole on every call.
///
/// A caller's string reaches the file system only after [`is_shortcode`] and [`is_file_name`]
/// accept it, and no component at or below the generation directory may be a symlink: the
/// generation directory and every directory of the name must be real directories, and the file a
/// regular file. The window between that check and the read is accepted, since only the VRE bridge
/// writes the subtree; the real bucket's adapter resolves without following symlinks instead
/// (`openat2`, `cap-std`).
pub struct LiveDepositedFiles {
    root: PathBuf,
}

impl LiveDepositedFiles {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The project's token; `Ok(None)` for an unknown project.
    fn token(&self, shortcode: &str) -> Result<Option<ReadyToken>, FilesError> {
        project_token(&self.root, shortcode).map_err(FilesError::unavailable)
    }
}

/// The Ready token of `shortcode` below `root`; `Ok(None)` for an unknown project. A token that
/// cannot be read or parsed is an error naming its path.
fn project_token(root: &Path, shortcode: &str) -> Result<Option<ReadyToken>, io::Error> {
    read_token(root, shortcode).map_err(|error| {
        let kind = match error {
            TokenError::Unreadable(kind) => kind,
            TokenError::Invalid(_) => io::ErrorKind::InvalidData,
        };
        with_path(&root.join(shortcode).join(TOKEN_FILE), io::Error::new(kind, error))
    })
}

impl DepositedFiles for LiveDepositedFiles {
    #[tracing::instrument(skip(self), fields(otel.kind = "internal"))]
    fn file(&self, shortcode: &str, name: &str) -> Result<Vec<u8>, FilesError> {
        let unknown_project = || FilesError::UnknownProject { shortcode: shortcode.to_string() };
        let unknown_file = || FilesError::UnknownFile { shortcode: shortcode.to_string(), name: name.to_string() };
        if !is_shortcode(shortcode) {
            return Err(unknown_project());
        }
        if !is_file_name(name) {
            return Err(unknown_file());
        }

        let Some(token) = self.token(shortcode)? else {
            return Err(unknown_project());
        };
        let Some(generation) = generation_dir(&self.root, shortcode, &token.provenance.generation) else {
            return Err(unknown_project());
        };
        check_generation(&generation).map_err(FilesError::unavailable)?;
        match read_below(&generation, name) {
            Read::Bytes(bytes) => Ok(bytes),
            Read::Absent => Err(unknown_file()),
            Read::Failed(error) => Err(FilesError::unavailable(error)),
        }
    }

    /// The token's provenance, `None` for an unknown project; a token that cannot be read or parsed
    /// is `Unavailable`, as for `file`.
    #[tracing::instrument(skip(self), fields(otel.kind = "internal"))]
    fn provenance(&self, shortcode: &str) -> Result<Option<Provenance>, FilesError> {
        Ok(self.token(shortcode)?.map(|token| port_provenance(token.provenance)))
    }
}

/// The token's provenance as the port carries it.
fn port_provenance(provenance: shared_stand_in::Provenance) -> Provenance {
    Provenance {
        generation: provenance.generation.to_string(),
        as_of: provenance.as_of,
        server: provenance.server,
        interim_format_version: provenance.interim_format_version,
        transformation_version: provenance.transformation_version,
        inputs_digest: provenance.inputs_digest,
    }
}

/// What a path below `<root>` is, read without following a symlink.
#[derive(PartialEq)]
enum Entry {
    Directory,
    File,
    /// Nothing, a symlink, or neither a directory nor a regular file.
    Neither,
}

/// The entry at `path`. An error other than absence is an error, so a directory the adapter may
/// not search is never taken for one that does not exist.
fn entry(path: &Path) -> io::Result<Entry> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(Entry::Directory),
        Ok(metadata) if metadata.is_file() => Ok(Entry::File),
        Ok(_) => Ok(Entry::Neither),
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
            Ok(Entry::Neither)
        }
        Err(error) => Err(error),
    }
}

/// `Ok` when `generation`, the directory a Ready token names, is a real directory; else an error
/// naming it.
fn check_generation(generation: &Path) -> Result<(), io::Error> {
    match entry(generation) {
        Ok(Entry::Directory) => Ok(()),
        Ok(_) => Err(with_path(
            generation,
            io::Error::other("the generation the Ready token names is not a directory"),
        )),
        Err(error) => Err(with_path(generation, error)),
    }
}

/// What reading a name below a generation directory found.
enum Read {
    Bytes(Vec<u8>),
    /// No regular file under the name: nothing, a symlink at or above it, or a special file.
    Absent,
    /// The name may hold a file that could not be read. The error names the path: logged, never
    /// served.
    Failed(io::Error),
}

/// The regular file `name` names below `generation`, whose `/`-separated segments must already
/// have passed [`is_file_name`]. Every directory of the name must be a real directory and the file
/// a regular file, each checked without following a symlink.
fn read_below(generation: &Path, name: &str) -> Read {
    let mut path = generation.to_path_buf();
    let mut segments = name.split('/');
    let file = segments.next_back().unwrap_or(name);
    for segment in segments {
        path.push(segment);
        match entry(&path) {
            Ok(Entry::Directory) => {}
            Ok(_) => return Read::Absent,
            Err(error) => return Read::Failed(with_path(&path, error)),
        }
    }
    path.push(file);
    match entry(&path) {
        Ok(Entry::File) => fs::read(&path).map_or_else(|error| Read::Failed(with_path(&path, error)), Read::Bytes),
        Ok(Entry::Directory) => Read::Failed(with_path(&path, io::ErrorKind::IsADirectory.into())),
        Ok(Entry::Neither) => Read::Absent,
        Err(error) => Read::Failed(with_path(&path, error)),
    }
}

/// `error` with a message naming `path`, since it is logged and never served.
fn with_path(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("cannot read {}: {error}", path.display()))
}

#[cfg(test)]
mod files_tests;
