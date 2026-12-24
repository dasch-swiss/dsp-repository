//! The VRE bridge's lift: one project's dump as the interim snapshot that
//! `FORMAT.md` beside this crate specifies. [`lift`] selects the dump's current
//! data, leaves out what the anonymous user may not fully view (the public
//! guard), and writes the rest with its access rights.

// Ported from dsp-incubator's dao-lift, which pre-dates these two (purely
// stylistic) lints: allowed crate-wide rather than rewriting ported code, so the
// diff against the source stays readable; `-D warnings` stays on for everything else.
#![allow(clippy::collapsible_if, clippy::too_many_arguments)]
// A lift failure is a `LiftError`: production code calls no `expect`, `unwrap`,
// `panic!` or `unreachable!`.
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::unwrap_used, clippy::panic, clippy::unreachable)
)]

mod dependents;
mod dump;
mod error;
mod guard;
#[cfg(test)]
mod guard_tests;
#[cfg(test)]
mod left_out_tests;
mod links;
#[cfg(test)]
mod links_tests;
mod model;
mod selection;
mod snapshot;
#[cfg(test)]
mod test_support;

use std::path::Path;

pub use error::LiftError;
pub use guard::{Problem, SubjectKind, Violation};
pub use selection::{LeftOut, SelectedFile, SelectedFiles};
pub use snapshot::{Handling, Kind, Snapshot, Stats, ValueKind, ViolationReport};

use crate::dump::Dump;
use crate::guard::Judgement;

/// The interim format version a snapshot follows, recorded in each Ready token.
/// Raised when a reader would read a snapshot differently (`FORMAT.md` §0).
pub const INTERIM_FORMAT_VERSION: u32 = 1;

/// Raised with any change to what is written for the same input.
pub const TRANSFORMATION_VERSION: u32 = 3;

/// A lifted project: its snapshot, what the run counted, for the caller to log,
/// the current file values of the snapshot's resources, for a DaTEI file mapping, and
/// how much the public guard left out.
#[derive(Debug)]
pub struct Lifted {
    pub snapshot: Snapshot,
    pub stats: Stats,
    pub files: SelectedFiles,
    pub left_out: LeftOut,
}

/// The snapshot of the unzipped dump at `dump_dir`; reads only its `data.nq` and
/// `ontology-*.nq`. Blocks, and holds the whole dump in memory.
pub fn lift(dump_dir: &Path) -> Result<Lifted, LiftError> {
    let dump = Dump::load(dump_dir).map_err(|e| LiftError::Dump(e.to_string()))?;
    lift_dump(dump)
}

/// Select, guard, filter, then build: the snapshot holds only what the guard passed.
fn lift_dump(dump: Dump) -> Result<Lifted, LiftError> {
    let read = snapshot::Read::of(dump)?;
    let selection = selection::select(&read.index, &read.subjects);
    let Judgement { rights, hidden, violations } = guard::check(&read.index, &read.subjects, &selection);
    if !violations.is_empty() {
        return Err(LiftError::Refused { violations });
    }
    let resources = dependents::left_out_resources(&read.index, &read.subjects, &read.ontology, &selection, &hidden);
    let (selection, left_out) = selection.without(&read.index, &read.subjects, &resources, &hidden);
    if left_out.resources > 0 && selection.resources().next().is_none() {
        return Err(LiftError::NothingPublic { left_out });
    }
    let rights = rights.of_selected(&selection);
    let files = selection::files(&read.index, &read.subjects, &selection);
    let mut stats = Stats::default();
    let snapshot = snapshot::build(read, &selection, &rights, &mut stats)?;
    Ok(Lifted { snapshot, stats, files, left_out })
}
