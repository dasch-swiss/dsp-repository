//! The replacement record: when each replaced generation of a project was replaced, so that it is
//! deleted only once it has been replaced for longer than [`GRACE_PERIOD`]. A reader may still
//! read a generation through a token it cached before the replacement.
//!
//! `<subtree>/<shortcode>/.replaced` holds one line per kept generation that no token names as
//! current, `<generation> <RFC 3339 UTC instant>`, and is rewritten whole through
//! `.replaced.tmp` and a rename. Only the bridge's clock writes the instants; no reader opens the
//! record.

use std::path::Path;
use std::{fs, io};

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use shared_stand_in::{Generation, REPLACEMENT_RECORD_FILE};

use crate::writer::write_new;
use crate::{entries, io_error, sync_dir, Result};

pub(crate) const RECORD_FILE: &str = REPLACEMENT_RECORD_FILE;
pub(crate) const RECORD_TEMP: &str = ".replaced.tmp";

/// How long a replaced generation stays after its replacement.
pub(crate) const GRACE_PERIOD: TimeDelta = TimeDelta::hours(1);

/// A line further ahead of `now` than this is not believed: a clock set back must not keep a
/// generation for longer than the grace period from now.
const FUTURE_TOLERANCE: TimeDelta = TimeDelta::minutes(5);

/// Far above what the bridge writes.
const RECORD_MAX_BYTES: u64 = 64 * 1024;

/// Deletes the generations in `project` (one subtree's project directory) that `current` does not
/// name and that were replaced more than [`GRACE_PERIOD`] before `now`, and returns how many it
/// deleted. A generation without a believable line gets one with `now` and stays, so a lost or
/// unreadable record makes a generation go late, never early. The record then keeps only the
/// lines of the generations that stay; a failure to write it is logged.
///
/// The one function a commit and recovery both delete through, so the two cannot diverge.
///
/// # Errors
///
/// When the project directory cannot be listed or a deletion fails.
pub(crate) fn delete_expired(project: &Path, current: &[Generation], now: DateTime<Utc>) -> Result<usize> {
    let before = read_record(project);
    let recorded = parse_lines(project, before.as_deref().unwrap_or_default());
    let mut generations: Vec<Generation> = entries(project)?
        .into_iter()
        .filter(|(_, kind, _)| kind.is_dir())
        .filter_map(|(name, _, _)| Generation::parse(&name))
        .filter(|generation| !current.contains(generation))
        .collect();
    generations.sort_by(|a, b| a.as_str().cmp(b.as_str()));

    let mut keep = current.to_vec();
    let mut lines = Vec::new();
    for generation in generations {
        let instant = match recorded.iter().find(|(named, _, _)| *named == generation) {
            Some((_, at, written)) if *at <= now + FUTURE_TOLERANCE => {
                if now - *at > GRACE_PERIOD {
                    continue;
                }
                (*written).to_owned()
            }
            found => {
                if found.is_some() {
                    tracing::warn!(path = %project.join(RECORD_FILE).display(), %generation, "replacement record line ahead of now ignored; the generation is kept another hour");
                }
                now.to_rfc3339_opts(SecondsFormat::Secs, true)
            }
        };
        lines.push(format!("{generation} {instant}\n"));
        keep.push(generation);
    }
    // Deleting first keeps the lines of generations a failed deletion leaves; a record write
    // that fails after it only makes the generations it would have stamped go later.
    let deleted = delete_generations_except(project, &keep)?;
    let after = lines.concat();
    if before.as_deref().unwrap_or_default() != after {
        if let Err(e) = write_record(project, &after) {
            tracing::warn!(path = %project.join(RECORD_FILE).display(), error = %e, "the replacement record cannot be written");
        }
    }
    Ok(deleted)
}

/// The record's text; `None` when there is none or it cannot be read, which keeps every
/// generation it would have named. Anything but a regular file of at most [`RECORD_MAX_BYTES`]
/// is unreadable: a symlink, a FIFO or a huge file must not stall the lock's holder.
fn read_record(project: &Path) -> Option<String> {
    let path = project.join(RECORD_FILE);
    let unreadable = |error: &dyn std::fmt::Display| {
        tracing::warn!(path = %path.display(), %error, "the replacement record cannot be read");
        None
    };
    match fs::symlink_metadata(&path) {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => None,
        Err(e) => unreadable(&e),
        Ok(metadata) if !metadata.is_file() || metadata.len() > RECORD_MAX_BYTES => {
            unreadable(&"not a regular file of a record's size")
        }
        Ok(_) => fs::read_to_string(&path).map_or_else(|e| unreadable(&e), Some),
    }
}

/// Each readable line's generation, instant and instant as written; a line that does not parse is
/// logged and left out, as if missing.
fn parse_lines<'a>(project: &Path, text: &'a str) -> Vec<(Generation, DateTime<Utc>, &'a str)> {
    let parse = |line: &'a str| {
        let (name, written) = line.split_once(' ')?;
        let at = DateTime::parse_from_rfc3339(written).ok()?.with_timezone(&Utc);
        Some((Generation::parse(name)?, at, written))
    };
    text.lines()
        .filter_map(|line| {
            let parsed = parse(line);
            if parsed.is_none() {
                tracing::warn!(path = %project.join(RECORD_FILE).display(), "replacement record line that does not parse ignored");
            }
            parsed
        })
        .collect()
}

/// Replaces the record with `text` by a rename, or removes it when `text` is empty.
fn write_record(project: &Path, text: &str) -> io::Result<()> {
    if text.is_empty() {
        return match fs::remove_file(project.join(RECORD_FILE)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let temp = project.join(RECORD_TEMP);
    let written = write_new(&temp, text.as_bytes()).and_then(|()| fs::rename(&temp, project.join(RECORD_FILE)));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    sync_dir(project);
    written
}

/// Deletes every generation directory in `project` but those in `keep`, and returns how many it
/// deleted. Entries that are not a real directory named like a generation are left alone.
/// Private, so that every deletion of a replaced generation goes through [`delete_expired`].
fn delete_generations_except(project: &Path, keep: &[Generation]) -> Result<usize> {
    let mut deleted = 0;
    for (name, kind, path) in entries(project)? {
        let Some(generation) = Generation::parse(&name) else {
            continue;
        };
        if kind.is_dir() && !keep.contains(&generation) {
            fs::remove_dir_all(&path).map_err(io_error(&path))?;
            deleted += 1;
        }
    }
    Ok(deleted)
}
