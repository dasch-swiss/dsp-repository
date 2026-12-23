//! Recovery of an interrupted refresh, and the removal of projects no longer on the allowlist.

use std::collections::BTreeSet;
use std::{fs, io};

use chrono::{DateTime, Utc};
use shared_names::is_shortcode;
use shared_stand_in::{entry_kind, EntryKind, Generation, TOKEN_FILE};

use crate::record::delete_expired;
use crate::writer::replace_token;
use crate::{
    delete_temp_tokens, has_token, io_error, list_project_dirs, sync_dir, Result, StoreError, Subtree, Subtrees,
    TokenState,
};

#[derive(Debug, Default)]
pub struct RecoveryReport {
    /// Projects whose `media` token was pointed back to the `sync` token's provenance.
    pub repointed: Vec<String>,
    /// Projects whose generations were left in place because a token could not be read.
    pub skipped: Vec<String>,
    /// Generation directories deleted, in both subtrees together.
    pub deleted_generations: usize,
    pub failed: Vec<(String, StoreError)>,
}

#[derive(Debug, Default)]
pub struct RemovalReport {
    /// Projects whose tokens were removed; their directories go in a later run.
    pub withdrawn: Vec<String>,
    /// Projects whose directories were deleted in both subtrees.
    pub deleted: Vec<String>,
    pub failed: Vec<(String, StoreError)>,
}

/// What recovering one project did: whether its `media` token was pointed back, and how many
/// generations were deleted, `None` when deletion was skipped.
struct Recovered {
    repointed: bool,
    deleted: Option<usize>,
}

impl Subtrees {
    /// Recovers each allowlisted project as [`recover_project`](Self::recover_project) does; a
    /// project that fails is reported and the others go on.
    #[must_use]
    pub fn recover(&self, allowlist: &[String], now: DateTime<Utc>) -> RecoveryReport {
        let mut report = RecoveryReport::default();
        for shortcode in allowlist {
            match self.recover_one(shortcode, now) {
                Ok(Recovered { repointed, deleted }) => {
                    if repointed {
                        report.repointed.push(shortcode.clone());
                    }
                    match deleted {
                        Some(deleted) => report.deleted_generations += deleted,
                        None => report.skipped.push(shortcode.clone()),
                    }
                }
                Err(e) => report.failed.push((shortcode.clone(), e)),
            }
        }
        report
    }

    /// Puts one project back into an agreeing state: when both tokens are valid with different
    /// provenance, the `media` token is rewritten from the `sync` token; then every generation
    /// neither token names as current that was replaced more than an hour before `now` (one
    /// without a line in the replacement record gets one with `now`), and every temporary token
    /// file, is deleted. A lone token is left as it is. When a token cannot be read, no
    /// generation is deleted: what it names is unknown, and a reader may be serving it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Shortcode`] for a name failing `is_shortcode`; an I/O error when a token
    /// cannot be rewritten or a deletion fails (a record that cannot be written is logged).
    pub fn recover_project(&self, shortcode: &str, now: DateTime<Utc>) -> Result<()> {
        self.recover_one(shortcode, now).map(|_| ())
    }

    fn recover_one(&self, shortcode: &str, now: DateTime<Utc>) -> Result<Recovered> {
        if !is_shortcode(shortcode) {
            return Err(StoreError::Shortcode(shortcode.to_owned()));
        }
        let mut repointed = false;
        let (sync, media) = match self.read_tokens(shortcode) {
            (TokenState::Valid(s), TokenState::Valid(m)) if s.provenance != m.provenance => {
                let project = self.root(Subtree::Media).join(shortcode);
                let temp = format!("{TOKEN_FILE}.{}.recover.tmp", s.provenance.generation);
                replace_token(&project, &temp, &s.to_bytes()).map_err(io_error(&project.join(TOKEN_FILE)))?;
                tracing::info!(project = shortcode, "media Ready token pointed back to the sync token");
                repointed = true;
                self.read_tokens(shortcode)
            }
            states => states,
        };
        let (Some(sync_current), Some(media_current)) = (sync.current_generation(), media.current_generation()) else {
            tracing::warn!(
                project = shortcode,
                "a Ready token cannot be read; every generation is left in place"
            );
            return Ok(Recovered { repointed, deleted: None });
        };
        let current: Vec<Generation> = sync_current.into_iter().chain(media_current).collect();
        let mut deleted = 0;
        for root in self.roots() {
            let project = root.join(shortcode);
            deleted += delete_expired(&project, &current, now)?;
            delete_temp_tokens(&project)?;
        }
        Ok(Recovered { repointed, deleted: Some(deleted) })
    }

    /// Withdraws the projects not on the allowlist: a shortcode directory with a token in either
    /// subtree loses its `sync` token, then its `media` token, and keeps its data; one that had no
    /// token at the run's start (`tokenless_at_start`) and still has none is deleted in both
    /// subtrees. Does nothing for an empty allowlist; never touches a name failing `is_shortcode`.
    ///
    /// # Errors
    ///
    /// When a subtree root cannot be listed; a project that fails is reported and the others go
    /// on.
    pub fn remove_unlisted(
        &self,
        allowlist: &[String],
        tokenless_at_start: &BTreeSet<String>,
    ) -> Result<RemovalReport> {
        let mut report = RemovalReport::default();
        if allowlist.is_empty() {
            return Ok(report);
        }
        let mut dirs = Vec::new();
        for root in self.roots() {
            dirs.extend(list_project_dirs(root)?);
        }
        for shortcode in unlisted(dirs, allowlist) {
            if self.roots().iter().any(|root| has_token(root, &shortcode)) {
                match self.withdraw(&shortcode) {
                    Ok(()) => report.withdrawn.push(shortcode),
                    Err(e) => report.failed.push((shortcode, e)),
                }
            } else if tokenless_at_start.contains(&shortcode) {
                match self.delete_project(&shortcode) {
                    Ok(()) => report.deleted.push(shortcode),
                    Err(e) => report.failed.push((shortcode, e)),
                }
            }
        }
        Ok(report)
    }

    /// Removes the `sync` token before the `media` token, the reverse of a replacement's order,
    /// so a reader that follows `sync` sees the project go before `media` changes.
    pub fn withdraw(&self, shortcode: &str) -> Result<()> {
        if !is_shortcode(shortcode) {
            return Err(StoreError::Shortcode(shortcode.to_owned()));
        }
        let [sync, media] = self.roots().map(|root| {
            let project = root.join(shortcode);
            let token = project.join(TOKEN_FILE);
            match fs::remove_file(&token) {
                Ok(()) => sync_dir(&project),
                Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {}
                Err(e) => return Err(io_error(&token)(e)),
            }
            Ok(())
        });
        sync.and(media)
    }

    fn delete_project(&self, shortcode: &str) -> Result<()> {
        for root in self.roots() {
            let project = root.join(shortcode);
            match entry_kind(&project) {
                Ok(EntryKind::Directory) => {
                    fs::remove_dir_all(&project).map_err(io_error(&project))?;
                }
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_error(&project)(e)),
                _ => {}
            }
        }
        Ok(())
    }
}

/// The directories of `dirs` that `allowlist` does not name, sorted; none for an empty allowlist,
/// which withdraws nothing.
pub(crate) fn unlisted(dirs: impl IntoIterator<Item = String>, allowlist: &[String]) -> BTreeSet<String> {
    if allowlist.is_empty() {
        return BTreeSet::new();
    }
    dirs.into_iter().filter(|shortcode| !allowlist.contains(shortcode)).collect()
}
