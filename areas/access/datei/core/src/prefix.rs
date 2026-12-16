//! The two name prefixes of the rendered edition, and the CSS identifier
//! tokeniser that decides where a prefixed word starts and ends.
//!
//! `tei-` names TEI elements only (`<tei-{name}>`, `<tei-x-{name}>` for a
//! foreign namespace). Everything else DaTEI itself emits into the edition
//! — marker classes, links, labels — is `datei-{group}…`.
//! Build every such name here; never spell the prefix as a literal.

/// Prefix of the custom element that renders a TEI element.
pub const TEI_PREFIX: &str = "tei-";

/// `datei_name!("driven-col")` is the literal `"datei-driven-col"`, for
/// `const` strings (CSS, JS) that cannot call [`datei_class`]. With no
/// argument it is the prefix itself — the one spelling of it, which
/// `concat!` (literals only) cannot take from a `const`. Exported, because `datei-store-build` and
/// `datei-web` write such strings too.
#[macro_export]
macro_rules! datei_name {
    () => {
        "datei-"
    };
    ($($part:literal),+) => {
        concat!($crate::datei_name!(), $($part),+)
    };
}
pub use crate::datei_name;

/// Prefix of every class, custom element and custom property DaTEI emits
/// into the edition on its own account.
pub const DATEI_PREFIX: &str = datei_name!();

/// Prefix of a reader toggle's URL parameter (`datei-{name}`); no other
/// product parameter starts with it.
pub const TOGGLE_PARAM_PREFIX: &str = DATEI_PREFIX;

/// The URL parameter of the reader toggle `name`.
pub fn toggle_param(name: &str) -> String {
    format!("{TOGGLE_PARAM_PREFIX}{name}")
}

/// The class of a reader toggle's form, and the prefix of its control id
/// (`datei-toggle-{name}`).
pub const TOGGLE_CLASS: &str = datei_name!("toggle");
const TOGGLE_CONTROL_ID_PREFIX: &str = datei_name!("toggle-");

/// The namespace of the attributes DaTEI stamps on the edition (`data-datei-`): a TEI attribute
/// never emits a name inside it.
pub const ATTR_NAMESPACE: &str = concat!("data-", datei_name!());

/// Prefix of the attribute that carries a toggle's state on the edition:
/// `data-datei-toggle-{name}`.
pub const TOGGLE_ATTR_PREFIX: &str = concat!("data-", datei_name!("toggle-"));

/// Prefix of the attribute that carries the level a realisation shows on the
/// edition: `data-datei-level-{realisation}`.
pub const LEVEL_ATTR_PREFIX: &str = concat!("data-", datei_name!("level-"));

/// The attribute that names the realisation a substituted element shows a
/// form of.
pub const SUBSTITUTED_REALISATION_ATTR: &str = concat!("data-", datei_name!("realisation"));

/// The attribute that carries the level a substituted element shows.
pub const SUBSTITUTED_LEVEL_ATTR: &str = concat!("data-", datei_name!("level"));

/// The attribute that carries the text a substituted element replaced.
pub const SUBSTITUTED_TEXT_ATTR: &str = concat!("data-", datei_name!("form-text"));

/// The id of the control of the reader toggle `name`.
pub fn toggle_control_id(name: &str) -> String {
    format!("{TOGGLE_CONTROL_ID_PREFIX}{name}")
}

/// The id of the legend or label that names the reader toggle `name`.
pub fn toggle_label_id(name: &str) -> String {
    format!("{TOGGLE_CONTROL_ID_PREFIX}{name}-label")
}

/// Prefix of a named slot's class: `datei-slot-{name}`.
pub const SLOT_CLASS_PREFIX: &str = datei_name!("slot-");

/// The grid container class, the class of a grid cell
/// (`datei-grid-cell`) and the prefix of a cell's positional classes
/// (`datei-grid-cell-r{R}-c{C}`).
pub const GRID_CLASS: &str = datei_name!("grid");
pub const GRID_CELL_CLASS: &str = datei_name!("grid-cell");
pub const GRID_CELL_PREFIX: &str = datei_name!("grid-cell-");

/// The class of a search-hit `<mark>`, and its approximate-match variant.
pub const SEARCH_HIT_CLASS: &str = datei_name!("search-hit");
pub const SEARCH_HIT_APPROXIMATE_CLASS: &str = datei_name!("search-hit-approximate");

/// The marker class stamped on a node a request's highlight selects.
///
/// The derived CSS block in `crate::processing::css_writer` targets the
/// same token; `tests/highlight_css_pairing.rs` pins the two together. The
/// `datei-behaviour-` and `datei-level-` prefixes are projected out of
/// `class` into `data-*` attributes by the emitter, so a highlight marker
/// must not start with either.
pub const HIGHLIGHT_CLASS: &str = datei_name!("highlight");

/// The class of an injected label.
pub const LABEL_CLASS: &str = datei_name!("label");

/// The link group: the `<datei-link>` component, its current-unit class,
/// the class of an entity link's `<a>`, the class of a back-link, the class
/// of a reference's number link, of its content link, of a link out of the
/// edition, of a reference's sign, of the button opening a reference's or
/// back-link's popover and of that popover (its id is the class with
/// `-{n}`), and the `<datei-link-marker>` element that numbers an entry.
pub const LINK_CLASS: &str = datei_name!("link");
pub const LINK_CURRENT_CLASS: &str = datei_name!("link-current");
pub const LINK_ENTITY_CLASS: &str = datei_name!("link-entity");
pub const LINK_BACK_CLASS: &str = datei_name!("link-back");
pub const LINK_NUMBER_CLASS: &str = datei_name!("link-number");
pub const LINK_CONTENT_CLASS: &str = datei_name!("link-content");
pub const LINK_EXTERNAL_CLASS: &str = datei_name!("link-external");
pub const LINK_SIGN_CLASS: &str = datei_name!("link-sign");
pub const LINK_TRIGGER_CLASS: &str = datei_name!("link-trigger");
pub const LINK_POPOVER_CLASS: &str = datei_name!("link-popover");
pub const LINK_MARKER_TAG: &str = datei_name!("link-marker");

/// The popover group: a popover slot's frame, its head row, the heading
/// that repeats its button's label, and the button that closes it.
pub const POPOVER_CLASS: &str = datei_name!("popover");
pub const POPOVER_HEAD_CLASS: &str = datei_name!("popover-head");
pub const POPOVER_LABEL_CLASS: &str = datei_name!("popover-label");
pub const POPOVER_CLOSE_CLASS: &str = datei_name!("popover-close");
/// A popover's content below its head row; it scrolls, the head stays.
pub const POPOVER_BODY_CLASS: &str = datei_name!("popover-body");

/// The IIIF image group: the inline group of an element's thumbnails or
/// links, the visually hidden image label a link shows after its own text,
/// the DOM id prefix of a viewer (`datei-iiif-image-viewer-{name}`), and the
/// no-JavaScript fallback a viewer holds until it opens, with its list of
/// links.
pub const IIIF_IMAGE_CLASS: &str = datei_name!("iiif-image");
pub const IIIF_IMAGE_LABEL_CLASS: &str = datei_name!("iiif-image-label");
pub const IIIF_IMAGE_VIEWER_ID_PREFIX: &str = datei_name!("iiif-image-viewer-");
pub const IIIF_IMAGE_FALLBACK_CLASS: &str = datei_name!("iiif-image-fallback");
pub const IIIF_IMAGE_LINKS_CLASS: &str = datei_name!("iiif-image-links");

/// The table container class, and the prefix of its part classes
/// (`datei-table-{name}`, `datei-table-row-{name}`, `datei-table-cell-…`).
pub const TABLE_CLASS: &str = datei_name!("table");
pub const TABLE_PREFIX: &str = datei_name!("table-");

/// The driven-view container class, and the prefix of its part classes.
pub const DRIVEN_CLASS: &str = datei_name!("driven");
pub const DRIVEN_PREFIX: &str = datei_name!("driven-");

/// Prefix of the id of a column-control button: `datei-driven-columns-opt-{witness}`.
pub const DRIVEN_COLUMNS_OPTION_PREFIX: &str = datei_name!("driven-columns-opt-");

/// Prefixes of the marker classes stamped from a source node:
/// `datei-no-{attr}` (an attribute the node lacks),
/// `datei-behaviour-{name}` and `datei-level-{n}`.
pub const NO_PREFIX: &str = datei_name!("no-");
pub const BEHAVIOUR_PREFIX: &str = datei_name!("behaviour-");
pub const LEVEL_PREFIX: &str = datei_name!("level-");

/// Prefix of a custom property of the driven view: `--datei-driven-{name}`.
pub const DRIVEN_VAR_PREFIX: &str = concat!("--", datei_name!("driven-"));

/// Prefix of DaTEI's theme variables, the custom properties the default
/// and DaSCH theme CSS read: `--datei-theme-{name}`.
pub const THEME_VAR_PREFIX: &str = concat!("--", datei_name!("theme-"));

/// Prefix of the tag of a foreign-namespace element, e.g. `tei-x-svg`;
/// keeps it from colliding with a TEI element of the same local name.
pub const FOREIGN_PREFIX: &str = "tei-x-";

/// Tag of a TEI-namespace element, e.g. `tei-p`.
pub fn element_tag(name: &str) -> String {
    format!("{TEI_PREFIX}{name}")
}

/// A DaTEI class or component name, e.g. `datei_class("link")` is
/// `datei-link`.
pub fn datei_class(suffix: &str) -> String {
    format!("{DATEI_PREFIX}{suffix}")
}

/// Whether `class` is a grid container, grid cell or slot class.
pub fn is_grid_or_slot_class(class: &str) -> bool {
    class == GRID_CLASS
        || class == GRID_CELL_CLASS
        || class.starts_with(GRID_CELL_PREFIX)
        || class.starts_with(SLOT_CLASS_PREFIX)
}

/// Where an identifier token sits in a CSS text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// Directly after a `.`.
    Class,
    /// Starts with `--`.
    CustomProperty,
    /// Anything else (element, id, property name, keyword, …).
    Other,
}

/// One identifier token: a maximal run of `[A-Za-z0-9_-]`, bytes of a
/// non-ASCII character, and `\`-escaped characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token<'a> {
    pub text: &'a str,
    /// Byte range of `text` in the scanned input.
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80
}

/// Whether `bytes[at]` opens an unquoted `url(…)`: a `(` whose next
/// non-whitespace byte is not a quote.
fn is_unquoted_url(bytes: &[u8], at: usize) -> bool {
    bytes.get(at) == Some(&b'(')
        && !matches!(bytes[at + 1..].iter().find(|b| !b.is_ascii_whitespace()), Some(b'"' | b'\''))
}

/// The end of the unquoted `url(…)` whose `(` is at `at`: just past its
/// closing `)`, or the end of the input when nothing closes it.
fn unquoted_url_end(bytes: &[u8], at: usize) -> usize {
    let mut i = at + 1;
    while i < bytes.len() && bytes[i] != b')' {
        i += if bytes[i] == b'\\' { 2 } else { 1 };
    }
    (i + 1).min(bytes.len())
}

/// Scan `text` as CSS and return its identifier tokens in order.
///
/// Quoted strings (`"…"`, `'…'`, so attribute values too) and `/* … */`
/// comments are skipped; a string no closing quote ends stops at the next
/// unescaped newline. `(`, `)`, `,`, `.`, `#`, `:`, `[`, whitespace and
/// combinators all end a token; a `\` outside a string takes the next
/// character into the identifier. An unquoted `url(…)` is one
/// [`TokenKind::Other`] token through its closing `)`.
pub fn css_tokens(text: &str) -> Vec<Token<'_>> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = match text[i + 2..].find("*/") {
                Some(rel) => i + 2 + rel + 2,
                None => bytes.len(),
            };
        } else if b == b'"' || b == b'\'' {
            i += 1;
            while i < bytes.len() && bytes[i] != b && bytes[i] != b'\n' {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            if bytes.get(i) == Some(&b) {
                i += 1;
            }
        } else if is_ident_byte(b) || b == b'\\' {
            let start = i;
            while i < bytes.len() && (is_ident_byte(bytes[i]) || bytes[i] == b'\\') {
                if bytes[i] == b'\\' {
                    i += 1;
                    i += text[i..].chars().next().map_or(0, char::len_utf8);
                } else {
                    i += 1;
                }
            }
            if text[start..i].eq_ignore_ascii_case("url") && is_unquoted_url(bytes, i) {
                i = unquoted_url_end(bytes, i);
            }
            let word = &text[start..i];
            let kind = if word.starts_with("--") {
                TokenKind::CustomProperty
            } else if start > 0 && bytes[start - 1] == b'.' {
                TokenKind::Class
            } else {
                TokenKind::Other
            };
            tokens.push(Token { text: word, start, end: i, kind });
        } else {
            i += 1;
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(css: &str) -> Vec<(&str, TokenKind)> {
        css_tokens(css).into_iter().map(|t| (t.text, t.kind)).collect()
    }

    #[test]
    fn builders_compose_from_the_constants() {
        assert_eq!(element_tag("p"), "tei-p");
        assert_eq!(format!("{FOREIGN_PREFIX}svg"), "tei-x-svg");
        assert_eq!(datei_class("link"), "datei-link");
        assert_eq!(SLOT_CLASS_PREFIX, "datei-slot-");
        assert_eq!(datei_name!("driven-col"), "datei-driven-col");
        assert_eq!(LINK_ENTITY_CLASS, "datei-link-entity");
        assert_eq!(LINK_BACK_CLASS, "datei-link-back");
    }

    #[test]
    fn grid_and_slot_classes_are_recognised() {
        for c in [
            "datei-grid",
            "datei-grid-cell",
            "datei-grid-cell-r1-c2",
            "datei-slot-body",
        ] {
            assert!(is_grid_or_slot_class(c), "{c}");
        }
        for c in ["datei-gridx", "datei-link", "grid-main", "tei-p"] {
            assert!(!is_grid_or_slot_class(c), "{c}");
        }
    }

    #[test]
    fn class_position_is_after_a_dot() {
        assert_eq!(
            words("tei-hi.datei-no-rend"),
            vec![("tei-hi", TokenKind::Other), ("datei-no-rend", TokenKind::Class)]
        );
    }

    #[test]
    fn hyphenated_words_are_one_token() {
        assert_eq!(words("datei-link"), vec![("datei-link", TokenKind::Other)]);
    }

    #[test]
    fn custom_properties_are_one_token() {
        assert_eq!(
            words("color: var(--tei-x);"),
            vec![
                ("color", TokenKind::Other),
                ("var", TokenKind::Other),
                ("--tei-x", TokenKind::CustomProperty)
            ]
        );
        assert_eq!(
            words("--datei-x: 1"),
            vec![("--datei-x", TokenKind::CustomProperty), ("1", TokenKind::Other)]
        );
    }

    #[test]
    fn strings_and_comments_are_skipped() {
        assert_eq!(
            words(r#"a[data-ana="datei-x"] b[x='datei-y'] /* datei-z */ c"#)
                .iter()
                .map(|(w, _)| *w)
                .collect::<Vec<_>>(),
            vec!["a", "data-ana", "b", "x", "c"]
        );
        assert_eq!(words(r#"a[x="q\"datei-w"] b"#).len(), 3);
    }

    #[test]
    fn unterminated_string_and_comment_end_the_scan() {
        assert_eq!(words("a \"datei-x"), vec![("a", TokenKind::Other)]);
        assert_eq!(words("a /* datei-x"), vec![("a", TokenKind::Other)]);
    }

    #[test]
    fn boundaries_separate_tokens() {
        let got: Vec<&str> = css_tokens("a(b),c.d#e:f[g] h>i+j~k").into_iter().map(|t| t.text).collect();
        assert_eq!(got, ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"]);
    }

    #[test]
    fn kinds_follow_the_preceding_byte() {
        assert_eq!(
            words("#id .c :hover"),
            vec![
                ("id", TokenKind::Other),
                ("c", TokenKind::Class),
                ("hover", TokenKind::Other)
            ]
        );
    }

    #[test]
    fn ranges_index_the_input() {
        let css = "x /* c */ .datei-link";
        let t = css_tokens(css).pop().unwrap();
        assert_eq!(&css[t.start..t.end], "datei-link");
        assert_eq!(t.kind, TokenKind::Class);
    }

    #[test]
    fn non_ascii_text_is_part_of_an_identifier() {
        assert_eq!(
            words("a \"é\" .b é"),
            vec![
                ("a", TokenKind::Other),
                ("b", TokenKind::Class),
                ("é", TokenKind::Other)
            ]
        );
        assert_eq!(words(".dté"), vec![("dté", TokenKind::Class)]);
        assert_eq!(words("ab-é"), vec![("ab-é", TokenKind::Other)]);
    }

    #[test]
    fn escaped_characters_belong_to_the_identifier() {
        assert_eq!(words(r".a\.dt"), vec![(r"a\.dt", TokenKind::Class)]);
        assert_eq!(words(r"x\é y"), vec![(r"x\é", TokenKind::Other), ("y", TokenKind::Other)]);
    }

    #[test]
    fn an_unquoted_url_is_one_token() {
        assert_eq!(
            words("a{background:url(img/dt-logo.png)} .dt{}"),
            vec![
                ("a", TokenKind::Other),
                ("background", TokenKind::Other),
                ("url(img/dt-logo.png)", TokenKind::Other),
                ("dt", TokenKind::Class)
            ]
        );
        assert_eq!(
            words("URL( .dt-x.png ) b"),
            vec![("URL( .dt-x.png )", TokenKind::Other), ("b", TokenKind::Other)]
        );
        assert_eq!(
            words(r"url(a\).dt-x) b"),
            vec![(r"url(a\).dt-x)", TokenKind::Other), ("b", TokenKind::Other)]
        );
        assert_eq!(words("url(.dt-x"), vec![("url(.dt-x", TokenKind::Other)]);
    }

    #[test]
    fn a_quoted_url_keeps_its_string_handling() {
        assert_eq!(
            words(r#"url("dt-x.png") url( 'dt-y' ) .b"#),
            vec![
                ("url", TokenKind::Other),
                ("url", TokenKind::Other),
                ("b", TokenKind::Class)
            ]
        );
    }

    #[test]
    fn url_is_one_token_only_before_a_parenthesis() {
        assert_eq!(
            words("url .a curl(b)"),
            vec![
                ("url", TokenKind::Other),
                ("a", TokenKind::Class),
                ("curl", TokenKind::Other),
                ("b", TokenKind::Other)
            ]
        );
    }

    #[test]
    fn a_stray_quote_does_not_swallow_the_next_lines() {
        assert_eq!(
            words("a \"b\n.datei-x { }"),
            vec![("a", TokenKind::Other), ("datei-x", TokenKind::Class)]
        );
    }
}
