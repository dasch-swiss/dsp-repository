//! [`Shortcode`]: the DSP shortcode a DaTEI project is keyed by.

use std::borrow::Borrow;
use std::error::Error;
use std::fmt;
use std::str::FromStr;

/// Four upper-case hexadecimal digits (`shared_names::is_shortcode`), e.g. `086A`. Parsing is the
/// only way to make one, so the hidden set, the project state and the robots check compare one
/// form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Shortcode(String);

/// The refused input of a failed [`Shortcode`] parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcodeError(pub String);

impl fmt::Display for ShortcodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} is not a shortcode: four upper-case hexadecimal digits are required",
            self.0
        )
    }
}

impl Error for ShortcodeError {}

impl Shortcode {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Shortcode {
    type Err = ShortcodeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if shared_names::is_shortcode(s) {
            Ok(Self(s.to_string()))
        } else {
            Err(ShortcodeError(s.to_string()))
        }
    }
}

/// Lets a map keyed by shortcode be looked up by its text; `Hash`, `Eq` and `Ord` agree with
/// those of `str`.
impl Borrow<str> for Shortcode {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Shortcode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_four_upper_case_hex_digits_parse() {
        for ok in ["086A", "083C", "0000"] {
            assert_eq!(ok.parse::<Shortcode>().unwrap().as_str(), ok);
        }
    }

    #[test]
    fn test_anything_else_is_refused() {
        for bad in ["086a", "86A", "0801a", "08/3", ""] {
            assert_eq!(bad.parse::<Shortcode>(), Err(ShortcodeError(bad.to_string())));
        }
    }

    #[test]
    fn test_error_quotes_the_refused_input() {
        let error = "0\n8".parse::<Shortcode>().unwrap_err();

        assert!(!error.to_string().contains('\n'), "{error}");
    }
}
