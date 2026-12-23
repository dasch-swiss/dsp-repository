//! Column mapping shared by the repository implementations.
//!
//! Ids and enums are stored as TEXT (see the migration for why), so reading them
//! back is a parse that can fail. These helpers turn that failure into a
//! `rusqlite` error naming the column, rather than a panic or a silent default —
//! a stored value the code does not recognise must not become a default.

use std::str::FromStr;

use jiff::Timestamp;
use rusqlite::types::Type;
use rusqlite::Row;
use uuid::Uuid;

pub(super) fn instant_column(row: &Row<'_>, index: usize) -> rusqlite::Result<Timestamp> {
    let raw: String = row.get(index)?;
    parsed_instant(&raw, index)
}

pub(super) fn optional_instant_column(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<Timestamp>> {
    let raw: Option<String> = row.get(index)?;
    raw.map(|raw| parsed_instant(&raw, index)).transpose()
}

fn parsed_instant(raw: &str, index: usize) -> rusqlite::Result<Timestamp> {
    raw.parse()
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(e)))
}

pub(super) fn uuid_column(row: &Row<'_>, index: usize) -> rusqlite::Result<Uuid> {
    let raw: String = row.get(index)?;
    Uuid::parse_str(&raw).map_err(|e| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(e)))
}

pub(super) fn optional_uuid_column(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<Uuid>> {
    let raw: Option<String> = row.get(index)?;
    raw.map(|raw| {
        Uuid::parse_str(&raw).map_err(|e| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(e)))
    })
    .transpose()
}

pub(super) fn optional_parsed_column<T>(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<T>>
where
    T: FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    let raw: Option<String> = row.get(index)?;
    raw.map(|raw| {
        raw.parse()
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(e)))
    })
    .transpose()
}

pub(super) fn parsed_column<T>(row: &Row<'_>, index: usize) -> rusqlite::Result<T>
where
    T: FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    let raw: String = row.get(index)?;
    raw.parse()
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(e)))
}

/// A `count(*)`/`changes()` result as `u64`. SQLite counts are signed and never
/// negative, so a negative value would mean the query was not a count.
#[cfg(test)]
pub(super) fn row_count(counted: i64) -> u64 {
    counted.max(0).unsigned_abs()
}

/// `query_row` reports an absent row as `QueryReturnedNoRows`, which every
/// `find` in this layer wants as `Ok(None)`: a project with no draft is the
/// ordinary case, not an error.
pub(super) trait OptionalRow<T> {
    fn optional_row(self) -> rusqlite::Result<Option<T>>;
}

impl<T> OptionalRow<T> for rusqlite::Result<T> {
    fn optional_row(self) -> rusqlite::Result<Option<T>> {
        match self {
            Ok(value) => Ok(Some(value)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(other) => Err(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_row_count_never_goes_negative() {
        assert_eq!(row_count(0), 0);
        assert_eq!(row_count(7), 7);
        assert_eq!(row_count(-1), 0);
    }

    #[test]
    fn test_optional_row_turns_a_missing_row_into_none() {
        let missing: rusqlite::Result<i64> = Err(rusqlite::Error::QueryReturnedNoRows);
        assert_eq!(missing.optional_row().unwrap(), None);
        assert_eq!(Ok::<_, rusqlite::Error>(7).optional_row().unwrap(), Some(7));
        // Any other error still has to surface.
        let broken: rusqlite::Result<i64> = Err(rusqlite::Error::InvalidColumnIndex(3));
        assert!(broken.optional_row().is_err());
    }
}
