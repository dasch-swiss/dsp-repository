//! The chrome contract: what a project's theme may set on the presenter's
//! chrome. Each token is a CSS custom property `--datei-{name}` with a value
//! type and the default the chrome stylesheet defines on `:root`; the
//! presenter's stylesheet tests hold `:root` to [`TOKENS`]. Each [`Part`] is
//! a name the chrome's markup carries in its `data-datei-part` attribute,
//! with the [`State`] attributes that element carries, so a theme's CSS
//! selects chrome elements without the chrome's internal class names.
//!
//! A token keeps its meaning for as long as it keeps its name: a change of
//! meaning is a rename. The contract's [`fingerprint`] changes with every
//! token added, removed, renamed or retyped, and not with a default, so a
//! project's recorded fingerprint tells it whether its theme still targets
//! the same contract.

use serde_json::{json, Map, Value};

use crate::ir::fingerprint_encoder::Encoder;
use crate::output::bundled_fonts;

/// A token's value type: the W3C Design Tokens types the chrome uses, and a
/// fixed keyword set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenType {
    Color,
    Dimension,
    FontFamily,
    FontWeight,
    Shadow,
    /// One of a fixed set of CSS keywords.
    Keyword(&'static [&'static str]),
}

impl TokenType {
    /// The type's name: the Design Tokens name, or `keyword`.
    pub fn name(self) -> &'static str {
        match self {
            TokenType::Color => "color",
            TokenType::Dimension => "dimension",
            TokenType::FontFamily => "fontFamily",
            TokenType::FontWeight => "fontWeight",
            TokenType::Shadow => "shadow",
            TokenType::Keyword(_) => "keyword",
        }
    }
}

/// One token of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenDef {
    /// The name after `--datei-`.
    pub name: &'static str,
    pub ty: TokenType,
    /// The value the chrome stylesheet gives it on `:root`.
    pub default: &'static str,
    /// What it colours, sets or sizes, for a theme's author.
    pub role: &'static str,
}

const FONT_STYLES: &[&str] = &["normal", "italic", "oblique"];
const TEXT_TRANSFORMS: &[&str] = &["none", "uppercase", "lowercase", "capitalize"];

const fn token(name: &'static str, ty: TokenType, default: &'static str, role: &'static str) -> TokenDef {
    TokenDef { name, ty, default, role }
}

use TokenType::{Color, Dimension, FontFamily, FontWeight, Keyword, Shadow};

/// Every token of the contract, in the order of the chrome stylesheet's
/// `:root`. A token whose meaning changes gets a new name, so the
/// [`fingerprint`] changes with it; editing a default alone changes
/// neither the name nor the fingerprint.
pub const TOKENS: &[TokenDef] = &[
    token("primary", Color, "#4a5867", "links and primary buttons"),
    token("primary-hover", Color, "#3d4955", "a hovered link or primary button"),
    token("primary-strong", Color, "#2c3540", "text on the tint; a current entry's text"),
    token("primary-tint", Color, "#ebeef1", "pressed buttons; hover fills"),
    token("current", Color, "var(--datei-primary-tint)", "a current entry's fill"),
    token("on-primary", Color, "#ffffff", "text on the primary colour"),
    token("surface", Color, "#f6f6f5", "the page"),
    token("surface-raised", Color, "#fafaf9", "the text, popovers and fields"),
    token("surface-sunken", Color, "#f0f0ef", "hover fills and message boxes"),
    token("surface-header", Color, "#e3e7eb", "the site header"),
    token(
        "surface-panel",
        Color,
        "#eceef1",
        "the side panels beside the text (TOC, finder)",
    ),
    token("ink", Color, "#2a2c2f", "text"),
    token("ink-2", Color, "#4c5056", "secondary text"),
    token("ink-3", Color, "#666b71", "labels and counts"),
    token("rule", Color, "#e5e6e6", "hairlines"),
    token("rule-strong", Color, "#cdd0d2", "button and card edges"),
    token(
        "control-edge",
        Color,
        "#868b91",
        "the edge of a field or select (3:1 on every surface)",
    ),
    token("focus", Color, "#4a5867", "the focus ring"),
    token(
        "hit",
        Color,
        "rgba(190, 120, 80, 0.22)",
        "the fill of a search hit or a requested node; notices",
    ),
    token("hit-edge", Color, "rgba(150, 90, 55, 0.55)", "the edge of a search hit"),
    token("hit-current", Color, "#e3c6b0", "the edge of a notice"),
    token("disabled-ink", Color, "#9da1a6", "disabled controls"),
    token("fault", Color, "#8a2b2b", "unresolved entries and errors"),
    token("backdrop", Color, "rgba(42, 44, 47, 0.28)", "an open popover's backdrop"),
    token(
        "shadow-pop",
        Shadow,
        "0 1px 2px rgba(28, 28, 26, 0.06), 0 8px 24px rgba(28, 28, 26, 0.12)",
        "a popover's shadow",
    ),
    token(
        "font-ui",
        FontFamily,
        "\"IBM Plex Sans\", system-ui, sans-serif",
        "the chrome's text",
    ),
    token(
        "font-meta",
        FontFamily,
        "\"IBM Plex Mono\", ui-monospace, monospace",
        "labels, counts and other meta text",
    ),
    token(
        "font-text",
        FontFamily,
        "\"Noto Serif\", Georgia, serif",
        "quoted edition text (snippets)",
    ),
    token("size-meta", Dimension, "11.5px", "meta labels"),
    token("size-small", Dimension, "13px", "small text: counts, notes, secondary links"),
    token("size-ui", Dimension, "14px", "controls and most chrome text"),
    token(
        "size-base",
        Dimension,
        "16px",
        "the chrome's base size; the edition title in the header",
    ),
    token("size-results", Dimension, "15px", "search and index pages"),
    token("size-heading", Dimension, "20px", "result view headings"),
    token("size-kicker", Dimension, "12px", "kickers above results"),
    token("size-chip", Dimension, "10.5px", "witness chips in results"),
    token("size-close", Dimension, "18px", "a popover's close button"),
    token("size-check", Dimension, "11px", "the check mark of a selected option"),
    token(
        "size-check-compact",
        Dimension,
        "10px",
        "the check mark in a compact option list",
    ),
    token("size-title", Dimension, "2.6em", "a page's main heading"),
    token("size-entry", Dimension, "1.1em", "entries of the main menu and the view list"),
    token("size-card", Dimension, "1.5em", "edition card titles"),
    token("size-fault", Dimension, "0.85em", "a view's fault note"),
    token("size-sign", Dimension, "0.8em", "the information sign of a popover button"),
    token("radius-1", Dimension, "2px", "small corners"),
    token("radius-2", Dimension, "4px", "controls' corners"),
    token("radius-3", Dimension, "6px", "cards' and popovers' corners"),
    token("control-h", Dimension, "30px", "control height"),
    token("page-measure", Dimension, "860px", "the width of a page-width view's text"),
    token(
        "text-min-width",
        Dimension,
        "30rem",
        "the narrowest the text gets beside the image pane",
    ),
    token(
        "image-pane-min-width",
        Dimension,
        "20rem",
        "the narrowest the image pane gets beside the text",
    ),
    token("header-bg", Color, "var(--datei-surface-header)", "the site header's fill"),
    token(
        "header-ink",
        Color,
        "var(--datei-ink)",
        "the edition title and page heading in the header",
    ),
    token(
        "header-title-font",
        FontFamily,
        "var(--datei-font-ui)",
        "the edition title in the header",
    ),
    token("header-logo-height", Dimension, "1.75em", "the header logo's height"),
    token(
        "header-link-ink",
        Color,
        "var(--datei-primary)",
        "the header's links and menu button",
    ),
    token(
        "header-link-hover-bg",
        Color,
        "var(--datei-primary-tint)",
        "a hovered header link",
    ),
    token(
        "header-link-current-bg",
        Color,
        "var(--datei-surface-raised)",
        "the current header link's fill",
    ),
    token(
        "header-link-current-ink",
        Color,
        "var(--datei-primary-strong)",
        "the current header link's text",
    ),
    token(
        "header-menu-bg",
        Color,
        "var(--datei-surface-raised)",
        "the open header menu's surface",
    ),
    token("header-menu-edge", Color, "var(--datei-rule)", "the open header menu's edge"),
    token(
        "header-menu-current-bg",
        Color,
        "var(--datei-current)",
        "the current link's fill in the open menu",
    ),
    token(
        "header-menu-current-ink",
        Color,
        "var(--datei-primary-strong)",
        "the current link's text in the open menu",
    ),
    token(
        "toc-heading-font",
        FontFamily,
        "var(--datei-font-ui)",
        "the main menu's headings",
    ),
    token(
        "toc-heading-style",
        Keyword(FONT_STYLES),
        "normal",
        "the main menu's headings: italic or not",
    ),
    token("toc-heading-weight", FontWeight, "500", "the main menu's headings"),
    token(
        "toc-heading-transform",
        Keyword(TEXT_TRANSFORMS),
        "uppercase",
        "the main menu's headings: capitals or not",
    ),
    token("toc-heading-ink", Color, "var(--datei-ink-3)", "the main menu's headings"),
    token(
        "toc-heading-rule",
        Color,
        "var(--datei-rule)",
        "the line under a main menu heading",
    ),
    token("toc-entry-ink", Color, "var(--datei-ink-2)", "TOC links"),
    token(
        "toc-entry-hover-bg",
        Color,
        "var(--datei-surface-raised)",
        "a hovered TOC link's fill",
    ),
    token(
        "toc-entry-hover-ink",
        Color,
        "var(--datei-primary)",
        "a hovered TOC link's text",
    ),
    token(
        "toc-current-bg",
        Color,
        "var(--datei-surface-raised)",
        "the panel TOC's current entry fill",
    ),
    token(
        "toc-current-ink",
        Color,
        "var(--datei-primary-strong)",
        "the panel TOC's current entry text",
    ),
    token("toc-indent", Dimension, "16px", "the indent of a panel TOC group's entries"),
    token(
        "toc-grid-edge",
        Color,
        "var(--datei-control-edge)",
        "the edge of a number-grid entry",
    ),
    token(
        "toc-grid-current-edge",
        Color,
        "var(--datei-primary)",
        "the mark under the current number-grid entry",
    ),
    token("chip-bg", Color, "transparent", "a finder chip's fill"),
    token("chip-ink", Color, "var(--datei-ink)", "a finder chip's text"),
    token("chip-edge", Color, "transparent", "a finder chip's edge"),
    token(
        "filter-head-ink",
        Color,
        "var(--datei-ink)",
        "filter headings in search and the finder",
    ),
    token(
        "content-bg",
        Color,
        "var(--datei-surface-raised)",
        "the edition's background, unless the edition's CSS paints it",
    ),
    token(
        "content-link-ink",
        Color,
        "LinkText",
        "links in the edition's text, unless the edition's CSS colours them",
    ),
    token(
        "content-link-visited-ink",
        Color,
        "VisitedText",
        "visited links in the edition's text, unless the edition's CSS colours them",
    ),
    token(
        "content-link-hover-ink",
        Color,
        "var(--datei-primary-hover)",
        "a hovered link in the edition's text, unless the edition's CSS colours it",
    ),
    token("iiif-image-stage", Color, "#111111", "an image viewer's stage behind the image"),
    token(
        "iiif-image-control",
        Color,
        "#ffffff",
        "the text of an image viewer's own toggles and panels",
    ),
    token(
        "iiif-image-control-bg",
        Color,
        "rgba(20, 20, 22, 0.82)",
        "the background of an image viewer's own toggles and panels",
    ),
    token(
        "iiif-image-focus",
        Color,
        "#ffffff",
        "the focus outline inside an image viewer (3:1 on its stage and panels)",
    ),
];

/// The chrome component a part belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    Header,
    /// The project page's table of contents.
    Menu,
    /// The table of contents in a reading page's panel.
    PanelToc,
    /// Shared by the main menu and the panel TOC.
    Toc,
}

impl Component {
    pub fn name(self) -> &'static str {
        match self {
            Component::Header => "header",
            Component::Menu => "menu",
            Component::PanelToc => "panel-toc",
            Component::Toc => "toc",
        }
    }
}

/// A state attribute a part's element carries where it applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// `aria-current`: the element is the current page or unit.
    AriaCurrent,
    /// `aria-expanded`: whether a toggle's group is open.
    AriaExpanded,
    /// `data-depth`: the entry's depth in its table of contents, from 0.
    DataDepth,
}

impl State {
    /// The attribute's name.
    pub fn attribute(self) -> &'static str {
        match self {
            State::AriaCurrent => "aria-current",
            State::AriaExpanded => "aria-expanded",
            State::DataDepth => "data-depth",
        }
    }
}

/// Declares [`Part`] with its `data-datei-part` names and descriptions,
/// and [`Part::ALL`] listing every variant, from one list.
macro_rules! parts {
    ($($variant:ident => $name:literal, $description:literal,)*) => {
        /// A named element of the chrome. The main menu and the panel TOC
        /// share the `toc-*` parts; a theme tells them apart by their root,
        /// e.g. `[data-datei-part~="menu"] [data-datei-part~="toc-entry"]`.
        /// A part keeps its meaning for as long as it keeps its name.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Part {
            $(#[doc = $description] $variant,)*
        }

        impl Part {
            pub const ALL: &'static [Part] = &[$(Part::$variant,)*];

            /// The name the `data-datei-part` attribute carries.
            pub fn name(self) -> &'static str {
                match self {
                    $(Part::$variant => $name,)*
                }
            }

            /// The element the part names, for a theme's author.
            pub fn description(self) -> &'static str {
                match self {
                    $(Part::$variant => $description,)*
                }
            }
        }
    };
}

parts! {
    Header => "header", "The site header of every edition screen.",
    HeaderLogo => "header-logo", "The theme's logo in the header: a link to `home_url`, or an image beside the title.",
    HeaderTitle => "header-title", "The edition's title, linking to its start.",
    HeaderHeading => "header-heading", "A reading, search or index page's heading in the header.",
    HeaderNav => "header-nav", "The header's links; on a narrow screen a menu, `[data-datei-part~=\"header-nav\"]:popover-open` when open.",
    HeaderNavLink => "header-nav-link", "A link of the header's navigation, inline or in the menu.",
    HeaderMenu => "header-menu", "The button opening the header's navigation as a menu on a narrow screen.",
    HeaderSearch => "header-search", "The view-scoped search form in the header of a reading page.",
    Menu => "menu", "The project page's table of contents.",
    PanelToc => "panel-toc", "The table of contents in a reading page's panel.",
    TocHeading => "toc-heading", "A branch's heading: in the menu, or in the panel, where a branch that does not hold the reader shows it as its toggle.",
    TocGroup => "toc-group", "A panel group: an entry with the entries below it.",
    TocToggle => "toc-toggle", "The link opening or closing a panel group.",
    TocEntry => "toc-entry", "A link to a unit, or an entry that does not resolve.",
    TocChildren => "toc-children", "The entries of an open panel group.",
    TocGrid => "toc-grid", "The entries of a panel group laid out as a number grid.",
    TocLine => "toc-line", "A row of the menu, or a line of parts in the panel.",
}

impl Part {
    /// The state attributes the part's element carries where they apply.
    pub fn states(self) -> &'static [State] {
        match self {
            Part::HeaderNavLink => &[State::AriaCurrent],
            Part::TocHeading | Part::TocGroup | Part::TocLine => &[State::DataDepth],
            Part::TocToggle => &[State::AriaExpanded],
            Part::TocEntry => &[State::AriaCurrent, State::DataDepth],
            Part::Header
            | Part::HeaderLogo
            | Part::HeaderTitle
            | Part::HeaderHeading
            | Part::HeaderNav
            | Part::HeaderMenu
            | Part::HeaderSearch
            | Part::Menu
            | Part::PanelToc
            | Part::TocChildren
            | Part::TocGrid => &[],
        }
    }

    pub fn component(self) -> Component {
        match self {
            Part::Header
            | Part::HeaderLogo
            | Part::HeaderTitle
            | Part::HeaderHeading
            | Part::HeaderNav
            | Part::HeaderNavLink
            | Part::HeaderMenu
            | Part::HeaderSearch => Component::Header,
            Part::Menu => Component::Menu,
            Part::PanelToc => Component::PanelToc,
            Part::TocHeading
            | Part::TocGroup
            | Part::TocToggle
            | Part::TocEntry
            | Part::TocChildren
            | Part::TocGrid
            | Part::TocLine => Component::Toc,
        }
    }
}

/// The fingerprint of the contract: a SHA-256 over the tokens' names and
/// types (a keyword type with its keywords) and the parts' names, states
/// and components, each in name order.
pub fn fingerprint() -> String {
    let parts: Vec<PartShape> = Part::ALL.iter().map(|p| shape(*p)).collect();
    fingerprint_of(TOKENS, &parts)
}

/// What the fingerprint reads of a part: its name, its component's name
/// and its state attributes.
type PartShape = (&'static str, &'static str, Vec<&'static str>);

fn shape(part: Part) -> PartShape {
    (
        part.name(),
        part.component().name(),
        part.states().iter().map(|s| s.attribute()).collect(),
    )
}

fn fingerprint_of(tokens: &[TokenDef], parts: &[PartShape]) -> String {
    let mut sorted: Vec<&TokenDef> = tokens.iter().collect();
    sorted.sort_by_key(|t| t.name);
    let mut e = Encoder::new();
    e.list(sorted.len());
    for token in sorted {
        e.str(token.name);
        e.str(token.ty.name());
        let keywords: Vec<String> = match token.ty {
            TokenType::Keyword(words) => words.iter().map(|w| w.to_string()).collect(),
            _ => Vec::new(),
        };
        e.strs(&keywords);
    }
    let mut parts: Vec<&PartShape> = parts.iter().collect();
    parts.sort_by_key(|(name, _, _)| *name);
    e.list(parts.len());
    for (name, component, states) in parts {
        e.str(name);
        e.str(component);
        let states: Vec<String> = states.iter().map(|s| s.to_string()).collect();
        e.strs(&states);
    }
    e.finish()
}

/// The JSON Schema of a project's `[project.theme]` table. It checks shape
/// only: a value's CSS syntax is checked when a configuration is applied.
/// Its `fonts` are the bundled catalog's families, so a font added to the
/// catalog changes the schema but not the fingerprint; its `fingerprint`
/// is the contract's, so a theme recorded against another contract fails.
pub fn json_schema() -> Value {
    let mut tokens = Map::new();
    for token in TOKENS {
        let mut schema = json!({
            "type": "string",
            "description": format!("{}: {}; default {}", token.role, token.ty.name(), token.default),
        });
        match token.ty {
            TokenType::Keyword(words) => schema["enum"] = json!(words),
            // TOML writes a weight as a bare number.
            TokenType::FontWeight => schema["type"] = json!(["string", "integer"]),
            _ => {}
        }
        tokens.insert(token.name.to_string(), schema);
    }
    let fonts: Vec<&str> = bundled_fonts::names().collect();
    let parts: Map<String, Value> = Part::ALL
        .iter()
        .map(|part| {
            let states: Vec<&str> = part.states().iter().map(|s| s.attribute()).collect();
            (
                part.name().to_string(),
                json!({
                    "description": part.description(),
                    "component": part.component().name(),
                    "states": states,
                }),
            )
        })
        .collect();
    sorted_keys(json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "DaTEI project chrome theme",
        "type": "object",
        "additionalProperties": false,
        "required": ["fingerprint"],
        "properties": {
            "tokens": {
                "type": "object",
                "additionalProperties": false,
                "properties": tokens,
            },
            "fonts": {
                "type": "array",
                "uniqueItems": true,
                "items": { "enum": fonts },
            },
            "logo_svg": { "type": "string" },
            "home_url": { "type": "string", "pattern": "^https?://" },
            "css": { "type": "string" },
            "fingerprint": { "const": fingerprint() },
        },
        // The parts a theme's `css` may select with `[data-datei-part~=…]`.
        "$defs": { "parts": parts },
    }))
}

/// `value` with every object's keys in sorted order. The published schema is byte-identical
/// whether or not `serde_json` keeps insertion order (its `preserve_order` feature, which this
/// repository's crate hub turns on for every crate).
fn sorted_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted_keys(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted_keys).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// A changed fingerprint makes every project's recorded theme
    /// fingerprint stale: accept it only for a deliberate contract change.
    #[test]
    fn the_fingerprint_is_the_recorded_one() {
        insta::with_settings!({
            description => "the chrome contract changed: every project's \
                [project.theme] fingerprint is now stale and `theme-check` \
                reports it as a break; a token whose meaning changed needs a new name"
        }, {
            insta::assert_snapshot!(fingerprint());
        });
    }

    #[test]
    fn the_schema_lists_exactly_the_contract_tokens() {
        let schema = json_schema();
        let listed: Vec<&str> = schema["properties"]["tokens"]["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut names: Vec<&str> = TOKENS.iter().map(|t| t.name).collect();
        names.sort();
        assert_eq!(listed, names);
    }

    #[test]
    fn the_schema_is_the_recorded_one() {
        insta::assert_snapshot!(serde_json::to_string_pretty(&json_schema()).unwrap());
    }

    /// The contract with the token `name` changed by `change`.
    fn changed(name: &str, change: impl FnOnce(&mut TokenDef)) -> Vec<TokenDef> {
        let mut tokens = TOKENS.to_vec();
        change(tokens.iter_mut().find(|t| t.name == name).unwrap());
        tokens
    }

    #[test]
    fn a_default_change_keeps_the_fingerprint() {
        let tokens = changed("primary", |t| t.default = "#000000");
        assert_eq!(fingerprint_of(&tokens, &all_shapes()), fingerprint());
    }

    #[test]
    fn a_rename_changes_the_fingerprint() {
        let tokens = changed("primary", |t| t.name = "primary-renamed");
        assert_ne!(fingerprint_of(&tokens, &all_shapes()), fingerprint());
    }

    #[test]
    fn a_type_change_changes_the_fingerprint() {
        let tokens = changed("primary", |t| t.ty = Dimension);
        assert_ne!(fingerprint_of(&tokens, &all_shapes()), fingerprint());
    }

    #[test]
    fn a_keyword_change_changes_the_fingerprint() {
        let tokens = changed("toc-heading-style", |t| t.ty = Keyword(&["normal", "italic"]));
        assert_ne!(fingerprint_of(&tokens, &all_shapes()), fingerprint());
    }

    #[test]
    fn the_token_order_does_not_change_the_fingerprint() {
        let mut tokens = TOKENS.to_vec();
        tokens.reverse();
        assert_eq!(fingerprint_of(&tokens, &all_shapes()), fingerprint());
    }

    fn all_shapes() -> Vec<PartShape> {
        Part::ALL.iter().map(|p| shape(*p)).collect()
    }

    /// The parts' shapes with the part `name` changed by `change`.
    fn changed_part(name: &str, change: impl FnOnce(&mut PartShape)) -> Vec<PartShape> {
        let mut parts = all_shapes();
        change(parts.iter_mut().find(|p| p.0 == name).unwrap());
        parts
    }

    #[test]
    fn a_removed_part_changes_the_fingerprint() {
        let mut parts = all_shapes();
        parts.retain(|p| p.0 != "toc-grid");
        assert_ne!(fingerprint_of(TOKENS, &parts), fingerprint());
    }

    #[test]
    fn a_part_rename_changes_the_fingerprint() {
        let parts = changed_part("toc-grid", |p| p.0 = "toc-numbers");
        assert_ne!(fingerprint_of(TOKENS, &parts), fingerprint());
    }

    #[test]
    fn a_state_change_changes_the_fingerprint() {
        let parts = changed_part("toc-entry", |p| p.2.pop().map(|_| ()).unwrap());
        assert_ne!(fingerprint_of(TOKENS, &parts), fingerprint());
    }

    #[test]
    fn a_component_change_changes_the_fingerprint() {
        let parts = changed_part("toc-entry", |p| p.1 = "menu");
        assert_ne!(fingerprint_of(TOKENS, &parts), fingerprint());
    }

    #[test]
    fn part_names_are_unique() {
        let mut names: Vec<&str> = Part::ALL.iter().map(|p| p.name()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), Part::ALL.len());
    }

    #[test]
    fn token_names_are_unique() {
        let mut names = HashSet::new();
        for token in TOKENS {
            assert!(names.insert(token.name), "{} twice", token.name);
        }
    }
}
