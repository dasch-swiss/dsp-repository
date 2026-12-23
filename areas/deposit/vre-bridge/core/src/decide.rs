//! Whether a project's refresh is forced, or asks the change check from which cutoff.

use std::fmt;

use chrono::{DateTime, TimeDelta, Utc};
use shared_stand_in::ReadyToken;
use vre_bridge_lift::{INTERIM_FORMAT_VERSION, TRANSFORMATION_VERSION};

use crate::settings::AllowlistEntry;
use crate::EmptyRecord;

/// How far before T the change check starts.
const CUTOFF_MARGIN: TimeDelta = TimeDelta::seconds(60);

/// What the running bridge writes into a token; a token that records anything else is refreshed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub interim_format_version: u32,
    pub transformation_version: u32,
    /// The project's shipped-input digest, as [`crate::inputs_digest`] computes it.
    pub inputs_digest: String,
}

impl Running {
    /// The running bridge's versions, with the project's shipped-input digest.
    #[must_use]
    pub fn new(inputs_digest: String) -> Self {
        Self {
            interim_format_version: INTERIM_FORMAT_VERSION,
            transformation_version: TRANSFORMATION_VERSION,
            inputs_digest,
        }
    }
}

/// What to do about a project whose tokens match the running bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Demand {
    IfChanged,
    IfOutputDiffers,
    Always,
}

/// Why a refresh is forced, whatever the change check would report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshReason {
    /// A subtree has no usable token: it is missing or broken, or the `sync` token's T cannot be
    /// read.
    MissingToken,
    /// A token names another server than the project's allowlist entry.
    OtherServer,
    /// A token records another interim format version than the running bridge's.
    InterimFormatVersion,
    /// A token records another transformation version than the running bridge's.
    TransformationVersion,
    /// A token records another shipped-input digest than the project's inputs have.
    InputsDigest,
    /// An operator asked.
    Operator,
}

impl RefreshReason {
    /// The reason as one word, for a log line.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingToken => "missing-token",
            Self::OtherServer => "other-server",
            Self::InterimFormatVersion => "interim-format-version",
            Self::TransformationVersion => "transformation-version",
            Self::InputsDigest => "inputs-digest",
            Self::Operator => "operator",
        }
    }
}

impl fmt::Display for RefreshReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a refresh does first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Refresh whatever the change check reports.
    Forced(RefreshReason),
    /// Ask the change check for resources changed at or after `cutoff`, T − 60 s at T's full
    /// precision; refresh only if it lists any.
    CheckChanges { cutoff: DateTime<Utc> },
    /// Take an export and refresh only if its output differs from what is online.
    CompareOutput,
}

struct Known<'a> {
    as_of: &'a str,
    server: &'a str,
    interim_format_version: u32,
    transformation_version: u32,
    inputs_digest: &'a str,
}

impl<'a> From<&'a ReadyToken> for Known<'a> {
    fn from(token: &'a ReadyToken) -> Self {
        let p = &token.provenance;
        Self {
            as_of: &p.as_of,
            server: &p.server,
            interim_format_version: p.interim_format_version,
            transformation_version: p.transformation_version,
            inputs_digest: &p.inputs_digest,
        }
    }
}

impl<'a> From<&'a EmptyRecord> for Known<'a> {
    fn from(record: &'a EmptyRecord) -> Self {
        Self {
            as_of: &record.as_of,
            server: &record.server,
            interim_format_version: record.interim_format_version,
            transformation_version: record.transformation_version,
            inputs_digest: &record.inputs_digest,
        }
    }
}

impl Known<'_> {
    fn mismatch(&self, entry: &AllowlistEntry, running: &Running) -> Option<RefreshReason> {
        if self.server != entry.server.as_str() {
            Some(RefreshReason::OtherServer)
        } else if self.interim_format_version != running.interim_format_version {
            Some(RefreshReason::InterimFormatVersion)
        } else if self.transformation_version != running.transformation_version {
            Some(RefreshReason::TransformationVersion)
        } else if self.inputs_digest != running.inputs_digest {
            Some(RefreshReason::InputsDigest)
        } else {
            None
        }
    }
}

/// What a refresh of `entry`'s project does first, given its tokens, or its empty record when it
/// has none.
///
/// The caller passes `None` for a token that is missing or broken, so both count as missing, and
/// `empty` only when neither token is there. Both tokens are compared with `running` and `entry`'s
/// server; T is the `sync` token's.
#[must_use]
pub fn decide(
    sync: Option<&ReadyToken>,
    media: Option<&ReadyToken>,
    empty: Option<&EmptyRecord>,
    entry: &AllowlistEntry,
    running: &Running,
    demand: Demand,
) -> Decision {
    let (known, other): (Known<'_>, Option<Known<'_>>) = match (sync, media, empty) {
        (Some(sync), Some(media), _) => (sync.into(), Some(media.into())),
        (None, None, Some(record)) => (record.into(), None),
        _ => return Decision::Forced(RefreshReason::MissingToken),
    };
    let mismatch = known
        .mismatch(entry, running)
        .or_else(|| other.and_then(|other| other.mismatch(entry, running)));
    if let Some(reason) = mismatch {
        return Decision::Forced(reason);
    }
    let cutoff = DateTime::parse_from_rfc3339(known.as_of)
        .ok()
        .and_then(|t| t.with_timezone(&Utc).checked_sub_signed(CUTOFF_MARGIN));
    match (demand, cutoff) {
        (Demand::Always, _) => Decision::Forced(RefreshReason::Operator),
        (Demand::IfChanged | Demand::IfOutputDiffers, None) => Decision::Forced(RefreshReason::MissingToken),
        (Demand::IfChanged, Some(cutoff)) => Decision::CheckChanges { cutoff },
        (Demand::IfOutputDiffers, Some(_)) => Decision::CompareOutput,
    }
}
