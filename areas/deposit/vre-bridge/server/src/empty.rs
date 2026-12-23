use tracing::warn;
use vre_bridge_core::EmptyRecord;
use vre_bridge_store::{EmptyRecords, Subtrees, TokenState};

pub(crate) fn empty_record(
    records: &EmptyRecords,
    shortcode: &str,
    tokens: (&TokenState, &TokenState),
) -> Option<EmptyRecord> {
    let (TokenState::Missing, TokenState::Missing) = tokens else {
        return None;
    };
    let text = records.read(shortcode)?;
    EmptyRecord::parse(&text)
        .inspect_err(
            |e| warn!(project = shortcode, error = %e, "an empty project's record is not valid; it counts as none"),
        )
        .ok()
}

pub(crate) fn read_empty_record(subtrees: &Subtrees, records: &EmptyRecords, shortcode: &str) -> Option<EmptyRecord> {
    let (sync, media) = subtrees.read_tokens(shortcode);
    empty_record(records, shortcode, (&sync, &media))
}
