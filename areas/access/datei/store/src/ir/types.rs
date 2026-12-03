pub use datei_core::ir::types::*;

/// The [`Gap`] stored in column `idx` of `row`; a value no gap names is out of range, as for an
/// integer column read into a narrower type.
pub fn get_gap(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Gap> {
    let value: i64 = row.get(idx)?;
    Gap::from_i64(value).ok_or(rusqlite::Error::IntegralValueOutOfRange(idx, value))
}
