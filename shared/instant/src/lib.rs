//! The one text a program writes an instant as.

use jiff::Timestamp;

pub mod json;

/// `2026-11-20T01:00:05.123Z`: UTC, cut to the millisecond, so that text order is time order.
#[must_use]
pub fn utc_millis(at: Timestamp) -> String {
    format!("{at:.3}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_an_instant_is_written_with_exactly_three_fractional_digits_and_never_later() {
        for (at, written) in [
            ("2026-08-01T02:03:04Z", "2026-08-01T02:03:04.000Z"),
            ("2026-08-01T02:03:04.5Z", "2026-08-01T02:03:04.500Z"),
            ("2026-08-01T02:03:04.999999999Z", "2026-08-01T02:03:04.999Z"),
            ("2026-08-01T02:03:04.123456+02:00", "2026-08-01T00:03:04.123Z"),
            ("1969-12-31T23:59:59.9999Z", "1969-12-31T23:59:59.999Z"),
        ] {
            assert_eq!(utc_millis(at.parse().unwrap()), written);
        }
    }
}
