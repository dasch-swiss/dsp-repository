//! The path prefix a host mounts the presenter under.

use std::str::FromStr;

/// The prefix every presenter URL starts with: empty (served at the host's
/// root) or `/seg(/seg)*` with no trailing slash, each segment a non-empty
/// run of RFC 3986 unreserved characters that is neither `.` nor `..`, so a
/// base is never changed by percent-encoding or dot-segment resolution.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Base(String);

/// The text given is not a valid [`Base`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "invalid base `{0}`: expected empty or `/segment(/segment)*` with no trailing slash, \
     each segment made of letters, digits, `-`, `.`, `_` or `~`, and not `.` or `..`"
)]
pub struct BaseError(String);

impl FromStr for Base {
    type Err = BaseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let valid = s.is_empty()
            || s.strip_prefix('/').is_some_and(|rest| {
                rest.split('/').all(|segment| {
                    !segment.is_empty()
                        && segment != "."
                        && segment != ".."
                        && segment
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'))
                })
            });
        if valid {
            Ok(Base(s.to_owned()))
        } else {
            Err(BaseError(s.to_owned()))
        }
    }
}

impl Base {
    /// Where the static files are served: `{base}/_static`.
    pub fn statics(&self) -> String {
        format!("{}/_static", self.0)
    }

    /// The base without a trailing slash; empty when served at the root.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_base_is_empty_or_slash_separated_unreserved_segments() {
        for ok in ["", "/a", "/a/b-c", "/a.b/_c~d"] {
            assert_eq!(ok.parse::<Base>().unwrap().as_str(), ok, "{ok}");
        }
    }

    #[test]
    fn anything_else_is_refused_with_the_input() {
        for bad in ["/", "/a/", "a", "/a//b", "/a b", "/.", "/a/..", "/a/./b", "/a{b}"] {
            assert_eq!(bad.parse::<Base>(), Err(BaseError(bad.to_owned())), "{bad}");
        }
    }
}
