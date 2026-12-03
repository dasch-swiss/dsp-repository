//! What a project has online: read only, for the bridge's project gauges.

use std::path::Path;
use std::time::SystemTime;
use std::{fs, io};

use shared_names::is_shortcode;
use shared_stand_in::TOKEN_FILE;

use crate::{Subtrees, TokenState};

/// A project's current generation, as both tokens name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Online {
    /// The modification time of the `sync` token.
    pub written_at: SystemTime,
    /// The generation's sizes, `None` when they cannot be measured.
    pub sizes: Option<OnlineSizes>,
}

/// The bytes of the regular files below the current generation, in each subtree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnlineSizes {
    pub sync: u64,
    pub media: u64,
}

impl Subtrees {
    /// The project's current generation, `None` unless both tokens are valid and name the same
    /// generation, and the `sync` token's modification time can be read. Writes nothing. A
    /// generation that cannot be measured leaves the sizes `None`, logged as a warning: the tokens
    /// alone decide whether the project is online.
    #[must_use]
    pub fn online(&self, shortcode: &str) -> Option<Online> {
        if !is_shortcode(shortcode) {
            return None;
        }
        let (TokenState::Valid(sync), TokenState::Valid(media)) = self.read_tokens(shortcode) else {
            return None;
        };
        let generation = &sync.provenance.generation;
        if *generation != media.provenance.generation {
            return None;
        }
        let sync_project = self.sync.join(shortcode);
        let media_project = self.media.join(shortcode);
        let written_at = fs::symlink_metadata(sync_project.join(TOKEN_FILE))
            .and_then(|m| m.modified())
            .inspect_err(|e| tracing::warn!(project = shortcode, error = %e, "cannot read the sync token's time"))
            .ok()?;
        let measure = || -> io::Result<OnlineSizes> {
            Ok(OnlineSizes {
                sync: bytes_below(&sync_project.join(generation.as_str()))?,
                media: bytes_below(&media_project.join(generation.as_str()))?,
            })
        };
        let sizes = measure()
            .inspect_err(|e| tracing::warn!(project = shortcode, error = %e, "cannot measure what is online"))
            .ok();
        Some(Online { written_at, sizes })
    }
}

/// The summed lengths of the regular files below `dir`, symlinks not followed.
fn bytes_below(dir: &Path) -> io::Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            total += bytes_below(&entry.path())?;
        } else if kind.is_file() {
            total += entry.metadata()?.len();
        }
    }
    Ok(total)
}
