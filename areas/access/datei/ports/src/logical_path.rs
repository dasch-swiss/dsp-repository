//! [`LogicalPath`]: a file's path relative to the edition's root.

use std::error::Error;
use std::fmt;

/// A file's path relative to the edition's root, e.g. `odd/tei.odd`.
///
/// It uses `/` separators and is never empty. It has no leading `/`, no
/// drive letter, no `\`, no NUL, and no empty, `.` or `..` segment.
///
/// It is compared byte-exact: Unicode is not normalised, so the NFC and
/// NFD forms of one name are two different paths.
///
/// [`LogicalPath::new`] is the only validation point; the field is private.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogicalPath(String);

/// A string refused as a [`LogicalPath`], naming it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogicalPathError {
    /// Not a logical path; `reason` says which rule it breaks.
    BadPath { path: String, reason: &'static str },
    /// A relative reference that resolves above the edition's root.
    PathEscapesRoot { path: String },
}

/// Paths are quoted with `{:?}`, so one holding a line break stays on one line.
impl fmt::Display for LogicalPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadPath { path, reason } => write!(f, "{path:?} is not a logical path: {reason}"),
            Self::PathEscapesRoot { path } => write!(f, "{path:?} leaves the edition's root"),
        }
    }
}

impl Error for LogicalPathError {}

impl TryFrom<String> for LogicalPath {
    type Error = LogicalPathError;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        LogicalPath::new(&s)
    }
}

impl From<LogicalPath> for String {
    fn from(p: LogicalPath) -> String {
        p.0
    }
}

impl LogicalPath {
    /// Validates `s` as a logical path.
    pub fn new(s: &str) -> Result<Self, LogicalPathError> {
        check(s).map_err(|reason| LogicalPathError::BadPath { path: s.to_string(), reason })?;
        Ok(Self(s.to_string()))
    }

    /// Resolves `rel` against this path's directory, collapsing `.` and
    /// `..` segments. A result that leaves the root is refused.
    ///
    /// `rel` itself must be relative and name a file: a leading `/`, a
    /// drive letter, a `\`, a NUL, an empty segment, or a `.` or `..` as
    /// the last segment is refused.
    pub fn join_relative(&self, rel: &str) -> Result<LogicalPath, LogicalPathError> {
        let bad = |reason: &'static str| LogicalPathError::BadPath { path: rel.to_string(), reason };
        if rel.is_empty() {
            return Err(bad(EMPTY));
        }
        if rel.starts_with('/') {
            return Err(bad(LEADING_SLASH));
        }
        if has_drive_letter(rel) {
            return Err(bad(DRIVE_LETTER));
        }
        if rel.contains('\0') {
            return Err(bad(NUL));
        }
        if rel.contains('\\') {
            return Err(bad(BACKSLASH));
        }

        let mut segments: Vec<&str> = self.0.split('/').collect();
        // The last segment is the file's name; `rel` resolves against its directory.
        segments.pop();
        for segment in rel.split('/') {
            match segment {
                "" => return Err(bad(EMPTY_SEGMENT)),
                "." => {}
                ".." => {
                    if segments.pop().is_none() {
                        return Err(LogicalPathError::PathEscapesRoot { path: rel.to_string() });
                    }
                }
                name => segments.push(name),
            }
        }
        if matches!(rel.rsplit('/').next(), Some("." | "..")) {
            return Err(bad(DIRECTORY));
        }
        LogicalPath::new(&segments.join("/"))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The last segment: the file's name.
    #[must_use]
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    /// Whether the two paths name one file on a case-insensitive disk:
    /// equal ignoring ASCII case. Every check that two paths collide
    /// compares through this.
    #[must_use]
    pub fn eq_ignore_ascii_case(&self, other: &LogicalPath) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

const EMPTY: &str = "empty path";
const LEADING_SLASH: &str = "path must be relative (no leading '/')";
const DRIVE_LETTER: &str = "drive-letter / Windows absolute path";
const NUL: &str = "path contains NUL byte";
const BACKSLASH: &str = "path contains backslash";
const EMPTY_SEGMENT: &str = "empty segment (consecutive '/' or trailing '/')";
const DOT_SEGMENT: &str = "path contains '.' or '..' segment";
const DIRECTORY: &str = "path names a directory ('.' or '..' last)";

fn has_drive_letter(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn check(s: &str) -> Result<(), &'static str> {
    if s.is_empty() {
        return Err(EMPTY);
    }
    if s.starts_with('/') {
        return Err(LEADING_SLASH);
    }
    if has_drive_letter(s) {
        return Err(DRIVE_LETTER);
    }
    if s.contains('\0') {
        return Err(NUL);
    }
    if s.contains('\\') {
        return Err(BACKSLASH);
    }
    for segment in s.split('/') {
        if segment.is_empty() {
            return Err(EMPTY_SEGMENT);
        }
        if segment == "." || segment == ".." {
            return Err(DOT_SEGMENT);
        }
    }
    Ok(())
}

impl fmt::Display for LogicalPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for LogicalPath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(s: &str) -> &'static str {
        match LogicalPath::new(s) {
            Err(LogicalPathError::BadPath { path, reason }) => {
                assert_eq!(path, s, "the error names the entry");
                reason
            }
            other => panic!("expected BadPath for {s:?}, got {other:?}"),
        }
    }

    fn path(s: &str) -> LogicalPath {
        LogicalPath::new(s).unwrap()
    }

    #[test]
    fn test_a_single_name_is_accepted() {
        assert_eq!(path("1553.xml").as_str(), "1553.xml");
    }

    #[test]
    fn test_a_nested_path_is_accepted() {
        assert_eq!(path("odd/sub/a.odd").as_str(), "odd/sub/a.odd");
    }

    #[test]
    fn test_a_hidden_segment_is_accepted() {
        assert_eq!(path(".well/a.xml").as_str(), ".well/a.xml");
    }

    #[test]
    fn test_a_name_with_dots_inside_is_accepted() {
        assert_eq!(path("a..b/c...xml").as_str(), "a..b/c...xml");
    }

    #[test]
    fn test_a_colon_after_the_first_byte_is_accepted() {
        assert_eq!(path("ab:c.xml").as_str(), "ab:c.xml");
    }

    #[test]
    fn test_an_empty_path_is_refused() {
        assert_eq!(reason(""), EMPTY);
    }

    #[test]
    fn test_a_leading_slash_is_refused() {
        assert_eq!(reason("/etc/passwd"), LEADING_SLASH);
    }

    #[test]
    fn test_a_drive_letter_is_refused() {
        assert_eq!(reason("C:/a.xml"), DRIVE_LETTER);
        assert_eq!(reason("c:a.xml"), DRIVE_LETTER);
    }

    #[test]
    fn test_a_backslash_is_refused() {
        assert_eq!(reason("odd\\a.odd"), BACKSLASH);
    }

    #[test]
    fn test_a_nul_is_refused() {
        assert_eq!(reason("a/b\0c.xml"), NUL);
    }

    #[test]
    fn test_an_empty_segment_is_refused() {
        assert_eq!(reason("a//b.xml"), EMPTY_SEGMENT);
        assert_eq!(reason("a/"), EMPTY_SEGMENT);
    }

    #[test]
    fn test_a_dot_segment_is_refused() {
        assert_eq!(reason("./a.xml"), DOT_SEGMENT);
        assert_eq!(reason("a/./b.xml"), DOT_SEGMENT);
    }

    #[test]
    fn test_a_dot_dot_segment_is_refused() {
        assert_eq!(reason("../etc/passwd"), DOT_SEGMENT);
        assert_eq!(reason("a/../b.xml"), DOT_SEGMENT);
    }

    #[test]
    fn test_unicode_forms_are_distinct_paths() {
        let nfc = path("\u{e9}.xml");
        let nfd = path("e\u{301}.xml");
        assert_ne!(nfc, nfd);
    }

    #[test]
    fn paths_differing_only_by_ascii_case_collide() {
        assert!(path("Briefe/A.xml").eq_ignore_ascii_case(&path("briefe/a.xml")));
        assert!(!path("a.xml").eq_ignore_ascii_case(&path("b.xml")));
    }

    #[test]
    fn test_display_and_as_ref_give_the_path() {
        let p = path("odd/a.odd");
        assert_eq!(p.to_string(), "odd/a.odd");
        assert_eq!(AsRef::<str>::as_ref(&p), "odd/a.odd");
    }

    #[test]
    fn paths_order_bytewise() {
        let mut v = [path("b.xml"), path("a/z.xml"), path("a.xml")];
        v.sort();
        let got: Vec<&str> = v.iter().map(LogicalPath::as_str).collect();
        assert_eq!(got, ["a.xml", "a/z.xml", "b.xml"]);
    }

    #[test]
    fn test_join_resolves_a_sibling() {
        assert_eq!(path("odd/a.odd").join_relative("b.odd").unwrap(), path("odd/b.odd"));
    }

    #[test]
    fn test_join_collapses_a_parent_segment() {
        assert_eq!(path("odd/sub/a.odd").join_relative("../b.odd").unwrap(), path("odd/b.odd"));
    }

    #[test]
    fn test_join_collapses_dot_segments() {
        assert_eq!(path("odd/a.odd").join_relative("./x/./b.odd").unwrap(), path("odd/x/b.odd"));
    }

    #[test]
    fn test_join_from_a_root_file_resolves_into_a_subdirectory() {
        assert_eq!(path("main.odd").join_relative("lib/b.odd").unwrap(), path("lib/b.odd"));
    }

    #[test]
    fn test_join_may_return_to_the_root() {
        assert_eq!(path("odd/a.odd").join_relative("../b.odd").unwrap(), path("b.odd"));
    }

    #[test]
    fn test_join_that_leaves_the_root_is_refused() {
        assert_eq!(
            path("odd/a.odd").join_relative("../../b.odd"),
            Err(LogicalPathError::PathEscapesRoot { path: "../../b.odd".to_string() })
        );
        assert_eq!(
            path("a.odd").join_relative("../b.odd"),
            Err(LogicalPathError::PathEscapesRoot { path: "../b.odd".to_string() })
        );
    }

    #[test]
    fn test_join_refuses_a_non_relative_reference() {
        let base = path("odd/a.odd");
        for (rel, want) in [
            ("", EMPTY),
            ("/b.odd", LEADING_SLASH),
            ("C:/b.odd", DRIVE_LETTER),
            ("..\\b.odd", BACKSLASH),
            ("b\0.odd", NUL),
            ("x//b.odd", EMPTY_SEGMENT),
        ] {
            assert_eq!(
                base.join_relative(rel),
                Err(LogicalPathError::BadPath { path: rel.to_string(), reason: want }),
                "{rel:?}"
            );
        }
    }

    #[test]
    fn test_join_refuses_a_directory_as_the_last_segment() {
        for (base, rel) in [
            ("odd/sub/a.odd", ".."),
            ("odd/sub/a.odd", "x/.."),
            ("odd/a.odd", "."),
            ("odd/a.odd", "x/."),
        ] {
            assert_eq!(
                path(base).join_relative(rel),
                Err(LogicalPathError::BadPath { path: rel.to_string(), reason: DIRECTORY }),
                "{base:?} + {rel:?}"
            );
        }
    }

    #[test]
    fn test_join_that_leaves_the_root_by_its_last_segment_is_refused() {
        assert_eq!(
            path("odd/a.odd").join_relative("../.."),
            Err(LogicalPathError::PathEscapesRoot { path: "../..".to_string() })
        );
    }

    #[test]
    fn test_join_that_resolves_to_the_root_itself_is_refused() {
        assert!(matches!(
            path("a.odd").join_relative("."),
            Err(LogicalPathError::BadPath { .. })
        ));
    }

    #[test]
    fn test_file_name_is_the_last_segment() {
        assert_eq!(path("odd/sub/a.odd").file_name(), "a.odd");
        assert_eq!(path("a.odd").file_name(), "a.odd");
    }
}
