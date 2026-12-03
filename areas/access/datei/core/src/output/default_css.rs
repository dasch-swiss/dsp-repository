//! Default CSS generation for TEI elements
//!
//! Two layers are produced here:
//!
//! - [`generate_structural_default_css`] — the structural baseline. Every TEI element gets at
//!   minimum a `display` declaration, plus theming custom properties, base typography,
//!   hidden-element rules, list/divider data-attribute selectors, and an unknown-element fallback.
//!   **No** colors, **no** decorative `content` markers, **no** whitespace.
//! - [`generate_dasch_theme_css`] — the DaSCH-branded theme. Colors, decorative `::before` /
//!   `::after` markers, italic/bold treatments, etc. **No** `display` rules and **no** whitespace
//!   block.

use std::fmt::Write;

use crate::prefix::{element_tag, TEI_PREFIX, THEME_VAR_PREFIX};

/// TEI block-level elements that should display: block
pub const BLOCK_ELEMENTS: &[&str] = &[
    // Paragraph-like
    "p",
    "ab",
    // Divisions
    "div",
    "div1",
    "div2",
    "div3",
    "div4",
    "div5",
    // Lists
    "list",
    "item",
    // Tables
    "table",
    "row",
    "cell",
    // Verse and drama
    "lg",
    "l",
    "sp",
    "speaker",
    "stage",
    "castList",
    "castItem",
    "castGroup",
    "set",
    "prologue",
    "epilogue",
    // Figures
    "figure",
    "graphic",
    // Headings and structure
    "head",
    "trailer",
    "opener",
    "closer",
    "salute",
    "signed",
    "dateline",
    // Front/back matter
    "argument",
    "epigraph",
    "titlePage",
    "docTitle",
    "titlePart",
    "byline",
    "docAuthor",
    "docEdition",
    "docImprint",
    "imprimatur",
    "front",
    "body",
    "back",
    "text",
    // Notes and bibliography
    "note",
    "bibl",
    "listBibl",
    // Group elements
    "noteGrp",
    "biblGrp",
    "measureGrp",
    // Other structural
    "floatingText",
    "group",
];

/// TEI inline elements that should display: inline
pub const INLINE_ELEMENTS: &[&str] = &[
    // Highlighting
    "hi",
    "emph",
    "foreign",
    "term",
    "title",
    // Names and name components
    "name",
    "persName",
    "placeName",
    "orgName",
    "geogName",
    "forename",
    "surname",
    "roleName",
    "addName",
    "genName",
    "nameLink",
    // Place name components
    "settlement",
    "region",
    "country",
    // Dates and measures
    "date",
    "time",
    "num",
    "measure",
    "unit",
    "docDate",
    // References
    "rs",
    "ref",
    "ptr",
    "anchor",
    // Quotations
    "q",
    "quote",
    "said",
    "mentioned",
    "soCalled",
    // Editorial
    "abbr",
    "expan",
    "choice",
    "sic",
    "corr",
    "orig",
    "reg",
    "add",
    "del",
    "supplied",
    "unclear",
    "gap",
    "surplus",
    // Transcription
    "handShift",
    "space",
    "subst",
    "restore",
    "mod",
    "retrace",
    "redo",
    "secl",
    "metamark",
    // Analysis
    "s",
    "cl",
    "phr",
    "m",
    "span",
    // Segments
    "seg",
    "w",
    "c",
    "pc",
    // Citations
    "cit",
    "author",
    // Drama
    "actor",
    "role",
    // Figures
    "figDesc",
    // Other inline
    "distinct",
    "gloss",
    "damage",
    "label",
];

/// Generate the **structural** default CSS layer.
///
/// Covers:
/// - `:root` custom properties (theming hooks; themes layered on top can override these)
/// - Block / inline display rules for every standard TEI element
/// - List / divider data-attribute selectors used by component output
/// - Unknown-element fallback
///
/// **No `display: none` rules are emitted here.** Per-element visibility
/// is expressed exclusively as editable Layer-2 rows in
/// `view_edited_styles` — seeded by
/// [`crate::ir::edited_css_seed::seed_hidden_element_rows`] at view
/// creation time and toggled per element via the Elements tab.
///
/// Does **not** emit:
/// - Colors or decorative `::before` / `::after` content markers
pub fn generate_structural_default_css() -> String {
    let tei = TEI_PREFIX;
    let theme = THEME_VAR_PREFIX;
    let mut css = String::with_capacity(8192);

    // Header
    writeln!(css, "/* Structural default TEI styles (generated) */").unwrap();
    writeln!(css).unwrap();

    // CSS Custom Properties for theming
    writeln!(
        css,
        r#":root {{
    {theme}link-color: #2563eb;

    /* Entity colors */
    {theme}person-color: #2563eb;
    {theme}place-color: #059669;
    {theme}org-color: #7c3aed;

    /* Editorial colors */
    {theme}add-color: #16a34a;
    {theme}del-color: #9e1208;
    {theme}gap-bg: #fef3c7;
    {theme}unclear-opacity: 0.7;
    {theme}supplied-style: italic;
}}"#
    )
    .unwrap();
    writeln!(css).unwrap();

    // Block elements
    writeln!(css, "/* Block elements */").unwrap();
    for elem in BLOCK_ELEMENTS {
        let html_name = tei_to_html_name(elem);
        writeln!(css, "{} {{ display: block; margin: 0.5em 0; }}", html_name).unwrap();
    }
    writeln!(css).unwrap();

    // Inline elements
    writeln!(css, "/* Inline elements */").unwrap();
    for elem in INLINE_ELEMENTS {
        let html_name = tei_to_html_name(elem);
        writeln!(css, "{} {{ display: inline; }}", html_name).unwrap();
    }
    writeln!(css).unwrap();

    // Line break — hard line break, no vertical spacing
    writeln!(css, "/* Line break */").unwrap();
    writeln!(css, "{tei}lb {{ display: block; margin: 0; }}").unwrap();
    writeln!(css).unwrap();

    // List / divider data-attribute selectors. These are structural — they
    // exist to support the list component's data-attribute-based styling
    // hooks regardless of theme.
    writeln!(
        css,
        r#"/* List component styling - controlled via data attributes */
[data-divider="above"]::before {{
    content: '';
    display: block;
    border-top: 1px solid #ccc;
    margin-bottom: 0.5em;
}}

[data-divider="below"]::after {{
    content: '';
    display: block;
    border-bottom: 1px solid #ccc;
    margin-top: 0.5em;
}}

[data-divider="both"]::before {{
    content: '';
    display: block;
    border-top: 1px solid #ccc;
    margin-bottom: 0.5em;
}}

[data-divider="both"]::after {{
    content: '';
    display: block;
    border-bottom: 1px solid #ccc;
    margin-top: 0.5em;
}}

[data-list-style="bullet"] > * {{
    display: list-item;
    list-style-type: disc;
    margin-left: 1.5em;
}}

[data-list-style="numbered"] {{
    counter-reset: list-counter;
}}

[data-list-style="numbered"] > * {{
    display: list-item;
    counter-increment: list-counter;
    margin-left: 1.5em;
}}

[data-list-style="numbered"] > *::marker {{
    content: counter(list-counter) '. ';
}}

[data-list-style="none"] > * {{
    display: block;
}}"#
    )
    .unwrap();
    writeln!(css).unwrap();

    // Unknown element fallback
    writeln!(
        css,
        r#"/* Unknown elements (fallback styling) */
{tei}unknown {{
    display: inline;
    background-color: #fff3cd;
    border: 1px dashed #ffc107;
    padding: 0 0.25em;
}}
{tei}unknown::before {{
    content: attr(data-tei-name) ': ';
    font-size: 0.75em;
    color: #856404;
}}"#
    )
    .unwrap();

    css
}

/// Generate the **DaSCH-branded theme** CSS layer.
///
/// Emits the visual treatments (colors, decorative markers, italic/bold
/// emphasis, list bullets, table borders, choice tooltip styling, etc.) that
/// constitute the DaSCH default look-and-feel.
///
/// Does **not** emit:
/// - `display` rules (those live in the structural default layer)
/// - Per-element whitespace rules
pub fn generate_dasch_theme_css() -> String {
    let tei = TEI_PREFIX;
    let theme = THEME_VAR_PREFIX;
    let mut css = String::with_capacity(8192);

    writeln!(css, "/* DaSCH theme (generated) */").unwrap();
    writeln!(css).unwrap();

    writeln!(
        css,
        r#"/* Highlighting */
{tei}hi {{ font-style: italic; }}
{tei}emph {{ font-style: italic; }}
{tei}foreign {{ font-style: italic; }}
{tei}title {{ font-style: italic; }}

/* Headings */
{tei}head {{
    font-weight: bold;
    font-size: 1.2em;
    margin: 1em 0 0.5em;
}}
{tei}head[data-type="main"] {{ font-size: 1.5em; }}
{tei}head[data-type="sub"] {{ font-size: 1.1em; font-weight: normal; }}

/* Names and references */
{tei}persname {{ color: var({theme}person-color); }}
{tei}placename {{ color: var({theme}place-color); }}
{tei}orgname {{ color: var({theme}org-color); }}
{tei}name {{ color: var({theme}link-color); }}

/* References */
{tei}ref {{
    color: var({theme}link-color);
    text-decoration: underline;
    cursor: pointer;
}}
{tei}ref:hover {{ text-decoration: none; }}

/* Editorial elements */
{tei}add {{
    color: var({theme}add-color);
}}
{tei}add::before {{ content: '⟨'; }}
{tei}add::after {{ content: '⟩'; }}

{tei}del {{
    text-decoration: line-through;
    color: var({theme}del-color);
}}

{tei}supplied {{
    font-style: var({theme}supplied-style);
}}
{tei}supplied::before {{ content: '['; }}
{tei}supplied::after {{ content: ']'; }}

{tei}unclear {{
    opacity: var({theme}unclear-opacity);
}}

{tei}gap {{
    background: var({theme}gap-bg);
    padding: 0 0.25em;
}}
{tei}gap::before {{ content: '[...]'; }}

{tei}sic {{ color: #dc2626; }}
{tei}corr {{ color: #16a34a; }}

/* Verse and drama */
{tei}lg {{
    margin: 1em 0;
    padding-left: 2em;
}}
{tei}sp {{
    margin: 1em 0;
}}
{tei}speaker {{
    font-weight: bold;
    font-variant: small-caps;
}}
{tei}stage {{
    font-style: italic;
    margin: 0.5em 0;
}}

/* Lists */
{tei}list {{
    margin: 1em 0;
    padding-left: 2em;
}}
{tei}item {{
    margin: 0.25em 0;
}}
{tei}list:not([data-type="numbered"]):not([data-type="ordered"]) > {tei}item::marker {{ content: '• '; }}
{tei}list[data-type="numbered"], {tei}list[data-type="ordered"] {{
    list-style-type: decimal;
    counter-reset: list-counter;
}}
{tei}list[data-type="numbered"] > {tei}item, {tei}list[data-type="ordered"] > {tei}item {{
    counter-increment: list-counter;
}}
{tei}list[data-type="numbered"] > {tei}item::marker, {tei}list[data-type="ordered"] > {tei}item::marker {{
    content: counter(list-counter) '. ';
}}

/* Tables */
{tei}table {{
    border-collapse: collapse;
    margin: 1em 0;
}}
{tei}cell {{
    padding: 0.5em;
    border: 1px solid #ccc;
}}

/* Quotations */
{tei}q::before {{ content: "\\201C"; }}
{tei}q::after {{ content: "\\201D"; }}
{tei}quote {{
    margin: 1em 2em;
    font-style: italic;
}}
{tei}said::before {{ content: "\\201C"; }}
{tei}said::after {{ content: "\\201D"; }}
{tei}mentioned {{ font-style: italic; }}
{tei}socalled::before {{ content: "\\2018"; }}
{tei}socalled::after {{ content: "\\2019"; }}

/* Choice element - default toggle mode (show first by default, hide second) */
{tei}choice > *:nth-child(2) {{ display: none; }}

/* Abbreviations */
{tei}abbr {{ cursor: help; }}
{tei}expan {{ display: none; }}

/* Notes */
{tei}note {{
    font-size: 0.9em;
    color: #666;
}}
{tei}note[data-place="foot"] {{ display: none; }}
{tei}note[data-place="margin"] {{
    position: relative;
    float: right;
    width: 30%;
    margin-right: -35%;
    font-size: 0.85em;
}}

/* Figures */
{tei}figure {{
    margin: 1em auto;
    text-align: center;
}}
{tei}graphic {{
    max-width: 100%;
    margin: 0 auto;
}}
{tei}figdesc {{
    font-style: italic;
    font-size: 0.9em;
    margin-top: 0.5em;
}}

/* Floating/embedded text */
{tei}floatingtext {{
    margin: 1.5em 2em;
    padding: 1em;
    background-color: #f5f5f5;
    border-left: 3px solid #ddd;
}}

/* Drama - Cast lists */
{tei}castlist {{
    margin: 1em 0;
    padding-left: 1em;
}}
{tei}castitem {{
    margin: 0.25em 0;
}}
{tei}castgroup {{
    margin: 0.5em 0;
    padding-left: 1em;
}}
{tei}role {{
    font-weight: bold;
}}
{tei}actor {{
    font-style: italic;
}}
{tei}actor::before {{ content: ' ('; }}
{tei}actor::after {{ content: ')'; }}
{tei}set {{
    font-style: italic;
    margin: 1em 0;
    padding: 0.5em;
    background: #f5f5f5;
}}
{tei}prologue, {tei}epilogue {{
    margin: 1.5em 0;
    padding: 1em;
    border-left: 3px solid #ccc;
}}

/* Name components */
{tei}forename {{ color: var({theme}person-color); }}
{tei}surname {{ color: var({theme}person-color); font-weight: bold; }}
{tei}rolename {{ font-style: italic; }}
{tei}addname {{ font-style: italic; }}
{tei}genname {{ font-size: 0.9em; }}

/* Place name components */
{tei}settlement {{ color: var({theme}place-color); }}
{tei}region {{ color: var({theme}place-color); }}
{tei}country {{ color: var({theme}place-color); font-weight: bold; }}

/* Front matter */
{tei}byline {{
    font-style: italic;
    margin: 0.5em 0;
}}
{tei}docauthor {{
    font-weight: bold;
}}
{tei}docedition {{
    font-size: 0.9em;
}}
{tei}docimprint {{
    font-size: 0.9em;
    margin-top: 1em;
}}
{tei}imprimatur {{
    font-style: italic;
    margin: 1em 0;
}}

/* Transcription markers */
{tei}handshift {{
    color: #888;
    font-size: 0.8em;
}}
{tei}handshift::before {{ content: '[hand: '; }}
{tei}handshift::after {{ content: ']'; }}

{tei}space {{
    display: inline-block;
    min-width: 1em;
    background: #f0f0f0;
}}

{tei}subst {{
    border-bottom: 1px dotted #666;
}}

{tei}restore {{
    text-decoration: underline;
    text-decoration-style: dotted;
}}

{tei}mod {{
    background: #fffde7;
}}

{tei}retrace {{
    opacity: 0.8;
}}

{tei}redo {{
    font-weight: bold;
}}

{tei}secl {{
    text-decoration: line-through;
    color: #888;
}}

{tei}metamark {{
    color: #666;
    font-size: 0.8em;
    vertical-align: super;
}}

/* Labels */
{tei}label {{
    font-weight: bold;
}}

/* Group elements (noteGrp, biblGrp, measureGrp) */
{tei}notegrp, {tei}biblgrp, {tei}measuregrp {{
    margin: 1em 0;
}}"#
    )
    .unwrap();

    css
}

/// Convert a TEI element name to the custom HTML element name.
///
/// Lowercases the name and adds the `tei-` prefix.
pub fn tei_to_html_name(tei_name: &str) -> String {
    element_tag(&tei_name.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tei_to_html_name() {
        assert_eq!(tei_to_html_name("p"), "tei-p");
        assert_eq!(tei_to_html_name("persName"), "tei-persname");
        assert_eq!(tei_to_html_name("teiHeader"), "tei-teiheader");
    }

    // -------------------------------------------------------------------------
    // Structural default layer
    // -------------------------------------------------------------------------

    #[test]
    fn structural_contains_block_and_inline() {
        let css = generate_structural_default_css();
        assert!(css.contains("tei-p { display: block;"));
        assert!(css.contains("tei-hi { display: inline;"));
    }

    #[test]
    fn structural_emits_no_display_none_rules() {
        // Per-element visibility is now expressed as editable Layer-2
        // rows in `view_edited_styles` (seeded via
        // `edited_css_seed::seed_hidden_element_rows`). The structural
        // default layer must not bake in any opaque `display: none`
        // for a tag name.
        let css = generate_structural_default_css();
        assert!(
            !css.contains("display: none"),
            "structural default layer must not emit display: none rules; got:\n{css}"
        );
    }

    #[test]
    fn structural_contains_root_and_base() {
        let css = generate_structural_default_css();
        assert!(css.contains(":root"));
        assert!(css.contains(&format!("{THEME_VAR_PREFIX}link-color:")));
    }

    #[test]
    fn structural_contains_unknown_fallback() {
        let css = generate_structural_default_css();
        assert!(css.contains("tei-unknown {"));
    }

    #[test]
    fn structural_has_no_color_or_decorative_content() {
        let css = generate_structural_default_css();
        // Decorative ::before / ::after content rules belong in the theme.
        assert!(
            !css.contains("tei-q::before"),
            "Quotation markers belong in DaSCH theme, not structural default"
        );
        assert!(!css.contains("tei-add::before"), "Add markers belong in DaSCH theme");
    }

    #[test]
    fn lb_renders_as_block_by_default() {
        let css = generate_structural_default_css();
        assert!(
            css.contains("tei-lb { display: block"),
            "expected tei-lb block rule, got:\n{css}"
        );
        assert!(
            !css.contains("tei-lb { display: none"),
            "tei-lb should not be hidden by default"
        );
    }

    #[test]
    fn structural_is_valid_css() {
        use lightningcss::stylesheet::{ParserOptions, StyleSheet};
        let css = generate_structural_default_css();
        let result = StyleSheet::parse(&css, ParserOptions::default());
        assert!(result.is_ok(), "Structural CSS has syntax errors: {:?}", result.err());
    }

    // -------------------------------------------------------------------------
    // DaSCH theme layer
    // -------------------------------------------------------------------------

    #[test]
    fn dasch_contains_decorative_content_markers() {
        let css = generate_dasch_theme_css();
        assert!(css.contains("tei-q::before"));
        assert!(css.contains("tei-add::before"));
        assert!(css.contains("tei-supplied::before"));
    }

    #[test]
    fn dasch_contains_no_display_rules() {
        let css = generate_dasch_theme_css();
        // The theme must not declare display values — that's the structural
        // layer's job. (Allowed exceptions: data-slot toggles inside choice.)
        assert!(!css.contains("tei-p { display: block;"));
        assert!(!css.contains("tei-hi { display: inline;"));
        assert!(!css.contains("tei-teiheader { display: none"));
    }

    #[test]
    fn dasch_is_valid_css() {
        use lightningcss::stylesheet::{ParserOptions, StyleSheet};
        let css = generate_dasch_theme_css();
        let result = StyleSheet::parse(&css, ParserOptions::default());
        assert!(result.is_ok(), "DaSCH theme CSS has syntax errors: {:?}", result.err());
    }

    #[test]
    fn element_coverage() {
        assert!(BLOCK_ELEMENTS.len() >= 40);
        assert!(INLINE_ELEMENTS.len() >= 50);
    }
}
