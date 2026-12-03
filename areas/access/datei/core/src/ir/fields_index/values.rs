//! Parsing of date and number values. Pure functions, no database.
//!
//! A date is a range of day numbers (proleptic Gregorian, 1970-01-01 = 0);
//! an open side is `None`.

/// The largest year magnitude accepted; keeps day numbers far from overflow.
const MAX_YEAR: i64 = 999_999_999;

/// Days since 1970-01-01 of a proleptic Gregorian date (Hinnant's
/// `days_from_civil`). `y` is astronomical: 0 = 1 BCE.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The astronomical year of a day number (days since 1970-01-01,
/// proleptic Gregorian; Hinnant's `civil_from_days`).
pub fn year_of_day(days: i64) -> i64 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let y = yoe + era * 400;
    if mp >= 10 {
        y + 1
    } else {
        y
    }
}

fn is_leap(y: i64) -> bool {
    y.rem_euclid(4) == 0 && (y.rem_euclid(100) != 0 || y.rem_euclid(400) == 0)
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if is_leap(y) => 29,
        _ => 28,
    }
}

/// Strips a trailing `Z` or `[+-]HH:MM`.
fn strip_timezone(s: &str) -> &str {
    if let Some(rest) = s.strip_suffix('Z') {
        return rest;
    }
    let b = s.as_bytes();
    if b.len() >= 6 {
        let t = &b[b.len() - 6..];
        if (t[0] == b'+' || t[0] == b'-')
            && t[1].is_ascii_digit()
            && t[2].is_ascii_digit()
            && t[3] == b':'
            && t[4].is_ascii_digit()
            && t[5].is_ascii_digit()
        {
            return &s[..s.len() - 6];
        }
    }
    s
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

/// The part of an `xs:dateTime` before `T`, if the time part has the form
/// `HH:MM…`; a plain date is returned as is.
fn date_part(s: &str) -> Option<&str> {
    match s.split_once('T') {
        None => Some(s),
        Some((date, time)) => {
            let b = time.as_bytes();
            let ok = b.len() >= 5
                && b[0].is_ascii_digit()
                && b[1].is_ascii_digit()
                && b[2] == b':'
                && b[3].is_ascii_digit()
                && b[4].is_ascii_digit();
            ok.then_some(date)
        }
    }
}

/// The inclusive day-number range (first day, last day) of one TEI date
/// literal: `[-]YYYY`, `[-]YYYY-MM`, `[-]YYYY-MM-DD`, an `xs:dateTime`
/// read as its date, with an optional timezone suffix.
pub fn parse_date(s: &str) -> Option<(i64, i64)> {
    let date = date_part(strip_timezone(s))?;
    let (neg, rest) = match date.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, date),
    };
    let mut parts = rest.split('-');
    let year_s = parts.next()?;
    if year_s.len() < 4 || !all_digits(year_s) || year_s.len() > 9 {
        return None;
    }
    let mut y: i64 = year_s.parse().ok()?;
    if y > MAX_YEAR {
        return None;
    }
    if neg {
        y = -y;
    }
    let month = match parts.next() {
        None => None,
        Some(m) => {
            if m.len() != 2 || !all_digits(m) {
                return None;
            }
            let m: i64 = m.parse().ok()?;
            if !(1..=12).contains(&m) {
                return None;
            }
            Some(m)
        }
    };
    let day = match parts.next() {
        None => None,
        Some(d) => {
            if d.len() != 2 || !all_digits(d) {
                return None;
            }
            Some(d.parse::<i64>().ok()?)
        }
    };
    if parts.next().is_some() {
        return None;
    }
    match (month, day) {
        (None, _) => Some((days_from_civil(y, 1, 1), days_from_civil(y, 12, 31))),
        (Some(m), None) => Some((days_from_civil(y, m, 1), days_from_civil(y, m, days_in_month(y, m)))),
        (Some(m), Some(d)) => {
            if d < 1 || d > days_in_month(y, m) {
                return None;
            }
            let n = days_from_civil(y, m, d);
            Some((n, n))
        }
    }
}

/// The day-number range a date attribute's value stands for: the date's
/// range at its precision, except that `notBefore` and `from` give only its
/// first day (the end open) and `notAfter` and `to` only its last day (the
/// start open). `None` when the value is no date.
pub fn date_range(attribute: &str, value: &str) -> Option<(Option<f64>, Option<f64>)> {
    let (first, last) = parse_date(value)?;
    let (first, last) = (Some(first as f64), Some(last as f64));
    Some(match attribute {
        "notBefore" | "from" => (first, None),
        "notAfter" | "to" => (None, last),
        _ => (first, last),
    })
}

/// A finite number in Rust's `f64` grammar, on the trimmed value.
pub fn parse_number(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i64, m: i64, d: i64) -> i64 {
        days_from_civil(y, m, d)
    }

    #[test]
    fn year_of_day_inverts_days_from_civil() {
        for (y, m, d) in [
            (1970, 1, 1),
            (1830, 1, 1),
            (1896, 12, 31),
            (2000, 2, 29),
            (0, 3, 1),
            (-1, 12, 31),
        ] {
            assert_eq!(year_of_day(days_from_civil(y, m, d)), y, "{y}-{m}-{d}");
        }
    }

    #[test]
    fn days_from_civil_pins() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(0, 3, 1), -719_468);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[test]
    fn year_month_day_ranges() {
        assert_eq!(parse_date("2023"), Some((day(2023, 1, 1), day(2023, 12, 31))));
        assert_eq!(parse_date("2024-02"), Some((day(2024, 2, 1), day(2024, 2, 29))));
        assert_eq!(parse_date("2023-02"), Some((day(2023, 2, 1), day(2023, 2, 28))));
        let d = day(2023, 5, 17);
        assert_eq!(parse_date("2023-05-17"), Some((d, d)));
        assert_eq!(parse_date("12345"), Some((day(12345, 1, 1), day(12345, 12, 31))));
    }

    #[test]
    fn leap_days() {
        assert!(parse_date("0000-02-29").is_some());
        assert!(parse_date("2000-02-29").is_some());
        assert!(parse_date("-0004-02-29").is_some());
        assert!(parse_date("1900-02-29").is_none());
        assert!(parse_date("2023-02-30").is_none());
        assert!(parse_date("-0100-02-29").is_none());
    }

    #[test]
    fn astronomical_years() {
        assert_eq!(parse_date("0000"), Some((day(0, 1, 1), day(0, 12, 31))));
        assert_eq!(parse_date("-0001"), Some((day(-1, 1, 1), day(-1, 12, 31))));
        // 0000 is 1 BCE and directly follows -0001.
        assert_eq!(day(0, 1, 1), day(-1, 12, 31) + 1);
    }

    #[test]
    fn invalid_forms() {
        for s in [
            "",
            "202",
            "+2023",
            "2023-13",
            "2023-00",
            "2023-1",
            "2023-01-00",
            "2023-01-32",
            "2023-01-01-01",
            "20x3",
            "2023-01-01T",
            "2023-01-01T1:00",
            "--2023",
            "1234567890",
        ] {
            assert_eq!(parse_date(s), None, "{s}");
        }
    }

    #[test]
    fn date_time_reads_as_its_date() {
        let d = day(2023, 5, 17);
        assert_eq!(parse_date("2023-05-17T10:30"), Some((d, d)));
        assert_eq!(parse_date("2023-05-17T10:30:15.5"), Some((d, d)));
    }

    #[test]
    fn timezone_suffix() {
        let d = day(2023, 5, 17);
        assert_eq!(parse_date("2023-05-17Z"), Some((d, d)));
        assert_eq!(parse_date("2023-05-17+02:00"), Some((d, d)));
        assert_eq!(parse_date("2023-05-17T10:30:00-05:00"), Some((d, d)));
        assert_eq!(parse_date("2023-05-17T10:30:00Z"), Some((d, d)));
        assert_eq!(parse_date("2023-05-17+0200"), None);
        assert_eq!(parse_date("2023-05+01:00"), Some((day(2023, 5, 1), day(2023, 5, 31))));
    }

    #[test]
    fn a_date_attribute_reads_its_range_and_a_bound_leaves_a_side_open() {
        let first = day(1250, 6, 1) as f64;
        let last = day(1250, 6, 30) as f64;
        assert_eq!(date_range("when", "1250-06"), Some((Some(first), Some(last))));
        assert_eq!(date_range("dated", "1250-06"), Some((Some(first), Some(last))));
        assert_eq!(date_range("notBefore", "1250-06"), Some((Some(first), None)));
        assert_eq!(date_range("from", "1250-06"), Some((Some(first), None)));
        assert_eq!(date_range("notAfter", "1250-06"), Some((None, Some(last))));
        assert_eq!(date_range("to", "1250-06"), Some((None, Some(last))));
        assert_eq!(date_range("when", "late"), None);
        assert_eq!(date_range("notBefore", "late"), None);
    }

    #[test]
    fn numbers() {
        assert_eq!(parse_number("5"), Some(5.0));
        assert_eq!(parse_number("-0.5"), Some(-0.5));
        assert_eq!(parse_number(".5"), Some(0.5));
        assert_eq!(parse_number("+5"), Some(5.0));
        assert_eq!(parse_number("1e3"), Some(1000.0));
        assert_eq!(parse_number("  7 \n"), Some(7.0));
        for s in ["inf", "-inf", "infinity", "NaN", "nan", "1e400", "1,5", "", "x"] {
            assert_eq!(parse_number(s), None, "{s}");
        }
    }
}
