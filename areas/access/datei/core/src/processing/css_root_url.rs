//! Root-relative `url()` targets in CSS declarations.
//!
//! The presenter is mounted under a base path, so a `url(/…)` or
//! `url(//…)` in configured CSS resolves against the host root and escapes
//! it. One predicate flags such a declaration; every store writer refuses a
//! body that carries one and seeds drop it.
//!
//! Detection is a real CSS parse: each declaration is parsed by
//! `lightningcss` and its `url()` dependencies (including `image-set()`
//! entries) are read after escape resolution, so `\75rl(/x)`, `url(\2f x)`
//! and `url(" /x")` are flagged while `url(` inside a string, a comment or
//! a longer identifier is not. A declaration `lightningcss` cannot parse is
//! not flagged here; the syntax validators own that.

use lightningcss::dependencies::Dependency;
use lightningcss::printer::PrinterOptions;
use lightningcss::stylesheet::{ParserOptions, StyleSheet};

/// A declaration whose `url()` target is root-relative. Its `Display` is the
/// one rejection message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootRelativeUrl {
    pub declaration: String,
}

impl std::fmt::Display for RootRelativeUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "`{}`: a root-relative url() escapes the base path", self.declaration)
    }
}

impl std::error::Error for RootRelativeUrl {}

impl From<RootRelativeUrl> for crate::ir::CoreError {
    fn from(e: RootRelativeUrl) -> Self {
        crate::ir::CoreError::InvalidConfig(e.to_string())
    }
}

/// `Ok` when no declaration in `css` has a root-relative `url()` target.
pub fn ensure_none(css: &str) -> Result<(), RootRelativeUrl> {
    match root_relative_url_declaration(css) {
        Some(declaration) => Err(RootRelativeUrl { declaration }),
        None => Ok(()),
    }
}

/// The first declaration in `css` with a root-relative `url()` target
/// (`/…` or `//…`), trimmed.
pub fn root_relative_url_declaration(css: &str) -> Option<String> {
    declarations(css)
        .into_iter()
        .find(|d| has_root_relative_url(d))
        .map(|d| d.trim().to_string())
}

/// The body of a seeded rule for `selector` without its root-relative-`url()`
/// declarations, each dropped one logged. A body with none is returned
/// byte-for-byte; the kept declarations of any other keep their original
/// text. The result is empty when every declaration was dropped.
pub fn seed_body(selector: &str, body: &str) -> String {
    let parts = declarations(body);
    if !parts.iter().any(|d| has_root_relative_url(d)) {
        return body.to_string();
    }
    let mut kept = Vec::new();
    for part in parts {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if has_root_relative_url(trimmed) {
            tracing::warn!(
                selector,
                declaration = trimmed,
                "dropped a root-relative url() declaration from a seeded rule"
            );
        } else {
            kept.push(trimmed);
        }
    }
    kept.join("; ")
}

fn has_root_relative_url(declaration: &str) -> bool {
    let css = format!("x {{ {declaration} }}");
    let Ok(sheet) = StyleSheet::parse(&css, ParserOptions::default()) else {
        return false;
    };
    let options = PrinterOptions {
        analyze_dependencies: Some(Default::default()),
        ..PrinterOptions::default()
    };
    let Ok(printed) = sheet.to_css(options) else {
        return false;
    };
    printed.dependencies.unwrap_or_default().iter().any(|dep| match dep {
        Dependency::Url(u) => is_root_relative(&u.url),
        Dependency::Import(i) => is_root_relative(&i.url),
    })
}

/// A browser strips leading whitespace from a URL and reads `\` as `/`.
fn is_root_relative(url: &str) -> bool {
    url.trim_start().starts_with(['/', '\\'])
}

/// Split on `;` outside parentheses, quotes and `/* … */` comments, so the
/// `;` in `url(data:…;base64,…)` or an apostrophe in a comment does not
/// confuse the split.
fn declarations(css: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let bytes = css.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == b'\\' {
                    i += 1;
                } else if b == q {
                    quote = None;
                }
            }
            None => match b {
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    i = match css[i + 2..].find("*/") {
                        Some(end) => i + 2 + end + 1,
                        None => bytes.len(),
                    };
                }
                b'\\' => i += 1,
                b'"' | b'\'' => quote = Some(b),
                b'(' => depth += 1,
                b')' => depth = (depth - 1).max(0),
                b';' if depth == 0 => {
                    out.push(&css[start..i]);
                    start = i + 1;
                }
                _ => {}
            },
        }
        i += 1;
    }
    out.push(&css[start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_root_relative_targets() {
        for css in [
            "background: url(/a)",
            "background: url( \"/a\" )",
            "background: URL('/a')",
            "background: url(//h/a)",
            "background: \\75rl(/a)",
            "background: url(\\2f a)",
            "background: url(\" /a\")",
            "background-image: image-set(\"/a.png\" 1x)",
            "src: url(/f.woff) format(\"woff\")",
        ] {
            assert!(root_relative_url_declaration(css).is_some(), "{css}");
        }
    }

    #[test]
    fn passes_other_targets() {
        for css in [
            "background: url(a.png)",
            "background: url(../a)",
            "background: url(https://h/a)",
            "background: url(data:image/png;base64,xx)",
            "background: url(#f)",
            "content: \"url(/x)\"",
            "/* url(/x) */ color: red",
            "--myurl: x",
            "color: red",
        ] {
            assert_eq!(root_relative_url_declaration(css), None, "{css}");
        }
    }

    #[test]
    fn names_the_first_flagged_declaration() {
        assert_eq!(
            root_relative_url_declaration("color: red; background: url(/a) ; margin: 0"),
            Some("background: url(/a)".to_string())
        );
    }

    #[test]
    fn rejection_names_the_declaration() {
        let err = ensure_none("background: url(/a)").unwrap_err();
        assert_eq!(
            err.to_string(),
            "`background: url(/a)`: a root-relative url() escapes the base path"
        );
        assert!(ensure_none("color: red").is_ok());
    }

    #[test]
    fn seed_drops_only_the_flagged_declaration() {
        assert_eq!(
            seed_body("x", "/* don't */ color: red; background: url(/x)"),
            "/* don't */ color: red"
        );
    }

    #[test]
    fn seed_returns_a_clean_body_byte_for_byte() {
        let body = " color: red;\n  background: url(a.png) ;";
        assert_eq!(seed_body("x", body), body);
    }

    #[test]
    fn seed_of_an_all_flagged_body_is_empty() {
        assert_eq!(seed_body("x", "background: url(/x); src: url(//h/y)"), "");
    }
}
