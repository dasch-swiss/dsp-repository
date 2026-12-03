//! Validation of a project's chrome theme, the `[project.theme]` table of
//! its configuration, against the [chrome contract](crate::chrome_contract).
//!
//! Every field is checked on its own: an invalid one is reported and left
//! out, and the rest of the theme stays. A report is a *break* when the
//! theme does not apply as its author wrote it, and a *note* otherwise
//! ([`ThemeReport::is_break`]).

use std::fmt;

use lightningcss::media_query::MediaList;
use lightningcss::properties::font::{FontFamily, FontWeight};
use lightningcss::properties::{Property, PropertyId};
use lightningcss::rules::style::StyleRule;
use lightningcss::rules::{CssRule, CssRuleList};
use lightningcss::selector::{Component, Selector};
use lightningcss::stylesheet::{ParserOptions, PrinterOptions, StyleSheet};
use lightningcss::traits::{Parse, ToCss};
use lightningcss::values::color::CssColor;
use lightningcss::values::length::Length;
use lightningcss::vendor_prefix::VendorPrefix;
use parcel_selectors::attr::AttrSelectorOperator;

use crate::chrome_contract::{self, Part, State, TokenDef, TokenType, TOKENS};
use crate::output::{bundled_fonts, svg_sanitise};

/// A field of a theme, as a report names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeField {
    /// `tokens.{name}`.
    Token(String),
    Tokens,
    Fonts,
    LogoSvg,
    HomeUrl,
    Css,
    Fingerprint,
    /// A key the theme table does not know.
    Other(String),
}

impl fmt::Display for ThemeField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ThemeField::Token(name) => write!(f, "tokens.{name}"),
            ThemeField::Tokens => f.write_str("tokens"),
            ThemeField::Fonts => f.write_str("fonts"),
            ThemeField::LogoSvg => f.write_str("logo_svg"),
            ThemeField::HomeUrl => f.write_str("home_url"),
            ThemeField::Css => f.write_str("css"),
            ThemeField::Fingerprint => f.write_str("fingerprint"),
            ThemeField::Other(key) => f.write_str(key),
        }
    }
}

/// A construct removed from a theme's CSS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    /// An `@import`: the theme's CSS loads nothing.
    Import,
    /// An `@layer` rule: the theme's CSS sits in the `project` layer.
    Layer,
    /// An `@media` rule on the viewport's size or orientation: the chrome
    /// owns its layout at every width.
    ViewportMedia,
    /// A declaration or at-rule with a `url()` other than a `data:` URL:
    /// the theme's CSS loads nothing.
    Url,
    /// A rule or selector that cannot be written back.
    Unprintable,
}

impl fmt::Display for Removed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Removed::Import => "@import",
            Removed::Layer => "@layer",
            Removed::ViewportMedia => "viewport @media",
            Removed::Url => "url()",
            Removed::Unprintable => "unprintable rule",
        })
    }
}

/// One problem found in a theme.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ThemeReport {
    #[error("{0}: no such token in the chrome contract")]
    UnknownToken(ThemeField),
    #[error("{field}: not a valid {expected}")]
    WrongType { field: ThemeField, expected: &'static str },
    #[error("{field}: {reason}")]
    Malformed { field: ThemeField, reason: String },
    #[error("{field}: font family \"{family}\" is not a bundled font")]
    FontOutsideCatalog { field: ThemeField, family: String },
    #[error("css: `{selector}` names \"{part}\", which is no part of the chrome contract")]
    UnknownPart { selector: String, part: String },
    #[error("css: {kind} removed: `{what}`")]
    Removed { kind: Removed, what: String },
    #[error("logo_svg: {0} removed")]
    SvgRemoved(String),
    #[error("home_url: `{0}` is not an http(s) URL without credentials")]
    NonHttpHomeUrl(String),
    #[error("fingerprint: missing; the chrome contract's is {expected}")]
    FingerprintMissing { expected: String },
    #[error("fingerprint: {found} is not the chrome contract's {expected}")]
    FingerprintDiffers { found: String, expected: String },
    #[error("css: `{0}` selects the edition's content, which the edition's own CSS styles; its rule is removed")]
    SelectsEdition(String),
    #[error("css: `{0}` selects outside the chrome contract")]
    SelectorOutsideContract(String),
    #[error("home_url: has no effect without logo_svg")]
    HomeUrlWithoutLogo,
}

impl ThemeReport {
    /// Whether the theme does not apply as written. The two notes are a
    /// selector outside the contract (its rule still applies) and a
    /// `home_url` without a logo.
    pub fn is_break(&self) -> bool {
        match self {
            ThemeReport::SelectorOutsideContract(_) | ThemeReport::HomeUrlWithoutLogo => false,
            ThemeReport::UnknownToken(_)
            | ThemeReport::WrongType { .. }
            | ThemeReport::Malformed { .. }
            | ThemeReport::FontOutsideCatalog { .. }
            | ThemeReport::UnknownPart { .. }
            | ThemeReport::Removed { .. }
            | ThemeReport::SvgRemoved(_)
            | ThemeReport::NonHttpHomeUrl(_)
            | ThemeReport::FingerprintMissing { .. }
            | ThemeReport::FingerprintDiffers { .. }
            | ThemeReport::SelectsEdition(_) => true,
        }
    }
}

/// The valid part of a theme, ready to serve.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValidTheme {
    /// Token overrides, `(name, CSS value)`, in name order.
    pub tokens: Vec<(&'static str, String)>,
    /// The bundled families to load: those `fonts` lists and those a font
    /// token's stack names, in that order, each once.
    pub fonts: Vec<&'static str>,
    /// The theme's CSS, filtered and serialised.
    pub css: Option<String>,
    /// The sanitised logo.
    pub logo_svg: Option<String>,
    pub home_url: Option<String>,
}

/// Validate `theme` field by field.
pub fn validate(theme: &toml::Table) -> (ValidTheme, Vec<ThemeReport>) {
    let mut valid = ValidTheme::default();
    let mut reports = Vec::new();
    let mut stack_fonts = Vec::new();
    for (key, value) in theme {
        match key.as_str() {
            "tokens" => match value.as_table() {
                Some(tokens) => {
                    for (name, value) in tokens {
                        let (token, families) = validate_token(name, value, &mut reports);
                        valid.tokens.extend(token);
                        stack_fonts.extend(families);
                    }
                }
                None => reports.push(malformed(ThemeField::Tokens, "not a table")),
            },
            "fonts" => valid.fonts = validate_fonts(value, &mut reports),
            "logo_svg" => valid.logo_svg = validate_logo(value, &mut reports),
            "home_url" => valid.home_url = validate_home_url(value, &mut reports),
            "css" => valid.css = validate_css(value, &mut reports),
            "fingerprint" => {}
            other => reports.push(malformed(ThemeField::Other(other.to_string()), "not a theme key")),
        }
    }
    for family in stack_fonts {
        if !valid.fonts.contains(&family) {
            valid.fonts.push(family);
        }
    }
    if valid.home_url.is_some() && !theme.contains_key("logo_svg") {
        reports.push(ThemeReport::HomeUrlWithoutLogo);
    }
    let expected = chrome_contract::fingerprint();
    match theme.get("fingerprint") {
        None => reports.push(ThemeReport::FingerprintMissing { expected }),
        Some(toml::Value::String(found)) if *found == expected => {}
        Some(toml::Value::String(found)) => {
            reports.push(ThemeReport::FingerprintDiffers { found: found.clone(), expected })
        }
        Some(_) => reports.push(ThemeReport::WrongType { field: ThemeField::Fingerprint, expected: "fingerprint" }),
    }
    (valid, reports)
}

fn malformed(field: ThemeField, reason: &str) -> ThemeReport {
    ThemeReport::Malformed { field, reason: reason.to_string() }
}

fn token_def(name: &str) -> Option<&'static TokenDef> {
    TOKENS.iter().find(|t| t.name == name)
}

/// A token's name and CSS value, when valid, and the bundled families its
/// stack names, for a font token.
fn validate_token(
    name: &str,
    value: &toml::Value,
    reports: &mut Vec<ThemeReport>,
) -> (Option<(&'static str, String)>, Vec<&'static str>) {
    let field = ThemeField::Token(name.to_string());
    let Some(def) = token_def(name) else {
        reports.push(ThemeReport::UnknownToken(field));
        return (None, Vec::new());
    };
    let text = match (value, def.ty) {
        (toml::Value::String(text), _) => text.clone(),
        (toml::Value::Integer(weight), TokenType::FontWeight) => weight.to_string(),
        _ => {
            reports.push(ThemeReport::WrongType { field, expected: def.ty.name() });
            return (None, Vec::new());
        }
    };
    match token_value(def.ty, &text) {
        Some((css, families)) => {
            let mut bundled = Vec::new();
            for family in families {
                match bundled_fonts::canonical_name(&family) {
                    Some(name) => bundled.push(name),
                    None => reports.push(ThemeReport::FontOutsideCatalog { field: field.clone(), family }),
                }
            }
            (Some((def.name, css)), bundled)
        }
        None => {
            reports.push(ThemeReport::WrongType { field, expected: def.ty.name() });
            (None, Vec::new())
        }
    }
}

/// `text` as a value of type `ty`, serialised, with the family names of
/// a font stack; `None` when it is not one. A reference to another token,
/// `var(--datei-{name})`, is a value of every type.
fn token_value(ty: TokenType, text: &str) -> Option<(String, Vec<String>)> {
    let text = text.trim();
    if let Some(name) = text.strip_prefix("var(--datei-").and_then(|rest| rest.strip_suffix(')')) {
        return token_def(name).map(|def| (format!("var(--datei-{})", def.name), Vec::new()));
    }
    let print = PrinterOptions::default;
    let css = match ty {
        TokenType::Color => CssColor::parse_string(text).ok()?.to_css_string(print()).ok()?,
        TokenType::Dimension => Length::parse_string(text).ok()?.to_css_string(print()).ok()?,
        TokenType::FontWeight => FontWeight::parse_string(text).ok()?.to_css_string(print()).ok()?,
        TokenType::Shadow => {
            let property = PropertyId::BoxShadow(VendorPrefix::None);
            match Property::parse_string(property, text, ParserOptions::default()).ok()? {
                shadow @ Property::BoxShadow(..) => shadow.value_to_css_string(print()).ok()?,
                _ => return None,
            }
        }
        TokenType::FontFamily => {
            let Property::FontFamily(families) =
                Property::parse_string(PropertyId::FontFamily, text, ParserOptions::default()).ok()?
            else {
                return None;
            };
            let named = families
                .iter()
                .filter_map(|family| match family {
                    FontFamily::FamilyName(name) => name.to_css_string(print()).ok(),
                    FontFamily::Generic(_) => None,
                })
                .map(|name| name.trim_matches('"').to_string())
                .collect();
            let css = Property::FontFamily(families).value_to_css_string(print()).ok()?;
            return Some((css, named));
        }
        TokenType::Keyword(words) => words.iter().find(|w| **w == text)?.to_string(),
    };
    Some((css, Vec::new()))
}

/// The bundled families `fonts` lists, in catalog casing.
fn validate_fonts(value: &toml::Value, reports: &mut Vec<ThemeReport>) -> Vec<&'static str> {
    let Some(items) = value.as_array() else {
        reports.push(malformed(ThemeField::Fonts, "not a list of family names"));
        return Vec::new();
    };
    let mut fonts = Vec::new();
    for item in items {
        let Some(family) = item.as_str() else {
            reports.push(ThemeReport::WrongType { field: ThemeField::Fonts, expected: "font family name" });
            continue;
        };
        match bundled_fonts::canonical_name(family) {
            Some(name) if !fonts.contains(&name) => fonts.push(name),
            Some(_) => {}
            None => {
                reports.push(ThemeReport::FontOutsideCatalog { field: ThemeField::Fonts, family: family.to_string() })
            }
        }
    }
    fonts
}

fn validate_logo(value: &toml::Value, reports: &mut Vec<ThemeReport>) -> Option<String> {
    let Some(svg) = value.as_str() else {
        reports.push(ThemeReport::WrongType { field: ThemeField::LogoSvg, expected: "SVG document" });
        return None;
    };
    match svg_sanitise::sanitise(svg) {
        Ok(sanitised) => {
            reports.extend(sanitised.removed.into_iter().map(ThemeReport::SvgRemoved));
            Some(sanitised.svg)
        }
        Err(error) => {
            reports.push(malformed(ThemeField::LogoSvg, &error.to_string()));
            None
        }
    }
}

fn validate_home_url(value: &toml::Value, reports: &mut Vec<ThemeReport>) -> Option<String> {
    let Some(text) = value.as_str() else {
        reports.push(ThemeReport::WrongType { field: ThemeField::HomeUrl, expected: "URL" });
        return None;
    };
    match url::Url::parse(text) {
        Ok(url)
            if matches!(url.scheme(), "http" | "https") && url.username().is_empty() && url.password().is_none() =>
        {
            Some(url.to_string())
        }
        _ => {
            reports.push(ThemeReport::NonHttpHomeUrl(text.to_string()));
            None
        }
    }
}

fn validate_css(value: &toml::Value, reports: &mut Vec<ThemeReport>) -> Option<String> {
    let Some(text) = value.as_str() else {
        reports.push(ThemeReport::WrongType { field: ThemeField::Css, expected: "stylesheet" });
        return None;
    };
    let mut sheet = match StyleSheet::parse(text, ParserOptions::default()) {
        Ok(sheet) => sheet,
        Err(error) => {
            reports.push(malformed(ThemeField::Css, &error.to_string()));
            return None;
        }
    };
    filter_rules(&mut sheet.rules, reports);
    match sheet.to_css(PrinterOptions::default()) {
        Ok(printed) => Some(printed.code),
        Err(error) => {
            reports.push(malformed(ThemeField::Css, &error.to_string()));
            None
        }
    }
}

/// A rule, abridged for a report.
fn abridged(css: &str) -> String {
    let line = css.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(80) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// Drop the constructs the theme's CSS may not hold, and report each one
/// and each selector outside the contract.
fn filter_rules(rules: &mut CssRuleList<'_>, reports: &mut Vec<ThemeReport>) {
    rules.0.retain_mut(|rule| {
        let text = rule.to_css_string(PrinterOptions::default()).ok();
        let mut remove = |kind: Removed| {
            reports.push(removal(kind, text.as_deref()));
            false
        };
        match rule {
            CssRule::Import(_) => remove(Removed::Import),
            CssRule::LayerStatement(_) | CssRule::LayerBlock(_) => remove(Removed::Layer),
            CssRule::Media(media) if is_viewport(&media.query) => remove(Removed::ViewportMedia),
            CssRule::Media(media) => {
                filter_rules(&mut media.rules, reports);
                true
            }
            CssRule::Supports(supports) => {
                filter_rules(&mut supports.rules, reports);
                true
            }
            CssRule::Container(container) => {
                filter_rules(&mut container.rules, reports);
                true
            }
            CssRule::Scope(scope) => {
                filter_rules(&mut scope.rules, reports);
                true
            }
            CssRule::StartingStyle(starting) => {
                filter_rules(&mut starting.rules, reports);
                true
            }
            CssRule::MozDocument(document) => {
                filter_rules(&mut document.rules, reports);
                true
            }
            CssRule::Style(style) => filter_style(style, reports),
            CssRule::Nesting(nesting) => filter_style(&mut nesting.style, reports),
            // Any other rule holds no rules of its own; it stays unless it
            // loads a resource or cannot be written back.
            _ => match &text {
                Some(css) if loads_a_resource(css) => remove(Removed::Url),
                Some(_) => true,
                None => remove(Removed::Unprintable),
            },
        }
    });
}

/// Classify a style rule's selectors, drop its declarations that load a
/// resource, and filter its nested rules; whether the rule stays. A rule
/// with a selector reaching into the edition's content, or one that cannot
/// be written back, goes.
fn filter_style(style: &mut StyleRule<'_>, reports: &mut Vec<ThemeReport>) -> bool {
    let mut keep = true;
    for selector in style.selectors.0.iter() {
        keep &= classify(selector, reports);
    }
    if !keep {
        return false;
    }
    for declarations in [
        &mut style.declarations.declarations,
        &mut style.declarations.important_declarations,
    ] {
        declarations.retain(|property| match property.to_css_string(false, PrinterOptions::default()) {
            Ok(css) if !loads_a_resource(&css) => true,
            text => {
                reports.push(removal(Removed::Url, text.ok().as_deref()));
                false
            }
        });
    }
    filter_rules(&mut style.rules, reports);
    true
}

/// The report of a removed construct, quoting its CSS when it could be
/// written.
fn removal(kind: Removed, css: Option<&str>) -> ThemeReport {
    ThemeReport::Removed { kind, what: abridged(css.unwrap_or("")) }
}

/// Whether a media query list asks about the viewport's size or
/// orientation; one that cannot be written back counts as asking.
fn is_viewport(query: &MediaList<'_>) -> bool {
    let Ok(text) = query.to_css_string(PrinterOptions::default()) else {
        return true;
    };
    ["width", "height", "aspect-ratio", "orientation"]
        .iter()
        .any(|feature| text.contains(feature))
}

/// Whether serialised CSS loads a resource, or may: a `url()` other than a
/// `data:` URL, a function that loads one from a string, or a backslash,
/// since an escape can spell such a function's name. Function names are
/// matched case-insensitively, as CSS reads them.
fn loads_a_resource(css: &str) -> bool {
    let css = css.to_ascii_lowercase();
    if css.contains('\\') {
        return true;
    }
    svg_sanitise::LOADING_FUNCTIONS.iter().any(|f| css.contains(f))
        || css.match_indices("url(").any(|(at, _)| {
            let target = css[at + 4..].trim_start().trim_start_matches(['"', '\'']);
            !target.starts_with("data:")
        })
}

/// What a walk over a selector found outside the contract.
#[derive(Default)]
struct Reach {
    /// Part names the contract does not have.
    unknown: Vec<String>,
    /// The selector names a `tei-*` element or the `.edition` wrapper.
    edition: bool,
}

/// Report a selector naming an unknown part, reaching into the edition's
/// content, or selecting outside the contract; whether its rule may stay.
fn classify(selector: &Selector<'_>, reports: &mut Vec<ThemeReport>) -> bool {
    let Ok(text) = selector.to_css_string(PrinterOptions::default()) else {
        reports.push(removal(Removed::Unprintable, None));
        return false;
    };
    let mut reach = Reach::default();
    let inside = within_contract(selector, &mut reach);
    for part in reach.unknown {
        reports.push(ThemeReport::UnknownPart { selector: text.clone(), part });
    }
    if reach.edition {
        reports.push(ThemeReport::SelectsEdition(text));
        return false;
    }
    if !inside {
        reports.push(ThemeReport::SelectorOutsideContract(text));
    }
    true
}

/// Whether every simple selector of `selector` is one the contract names:
/// a part (`[data-datei-part~=…]`), a state attribute, `:root`, `*`, a
/// pseudo-class or pseudo-element, or a list of such selectors. What it
/// meets outside the contract goes to `reach`.
fn within_contract(selector: &Selector<'_>, reach: &mut Reach) -> bool {
    let mut inside = true;
    for component in selector.iter_raw_match_order() {
        let ok = match component {
            Component::Combinator(_)
            | Component::ExplicitUniversalType
            | Component::Root
            | Component::Nth(_)
            | Component::NonTSPseudoClass(_)
            | Component::PseudoElement(_) => true,
            Component::AttributeInNoNamespaceExists { local_name, .. } => is_contract_attribute(&local_name.0),
            Component::AttributeInNoNamespace { local_name, operator, value, .. }
                if &*local_name.0 == "data-datei-part" =>
            {
                if matches!(operator, AttrSelectorOperator::Includes | AttrSelectorOperator::Equal) {
                    for name in value.0.split_whitespace() {
                        if !Part::ALL.iter().any(|p| p.name() == name) {
                            reach.unknown.push(name.to_string());
                        }
                    }
                    true
                } else {
                    false
                }
            }
            Component::AttributeInNoNamespace { local_name, .. } => is_contract_attribute(&local_name.0),
            Component::Is(list) | Component::Where(list) | Component::Negation(list) | Component::Any(_, list) => {
                // Every member is visited, so each names its unknown parts.
                let mut all = true;
                for member in list.iter() {
                    all &= within_contract(member, reach);
                }
                all
            }
            Component::LocalName(element) => {
                reach.edition |= element.name.0.starts_with(crate::prefix::TEI_PREFIX);
                false
            }
            Component::Class(class) => {
                reach.edition |= &*class.0 == "edition";
                false
            }
            _ => false,
        };
        inside &= ok;
    }
    inside
}

fn is_contract_attribute(name: &str) -> bool {
    name == "data-datei-part"
        || [State::AriaCurrent, State::AriaExpanded, State::DataDepth]
            .iter()
            .any(|state| state.attribute() == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `body` as a theme carrying the contract's fingerprint.
    fn theme(body: &str) -> toml::Table {
        let mut theme: toml::Table = toml::from_str(body).expect("theme toml");
        theme
            .entry("fingerprint")
            .or_insert_with(|| chrome_contract::fingerprint().into());
        theme
    }

    fn reports(body: &str) -> Vec<ThemeReport> {
        validate(&theme(body)).1
    }

    /// The one report `body` yields, and whether it is a break.
    fn only_report(body: &str) -> (ThemeReport, bool) {
        let mut reports = reports(body);
        assert_eq!(reports.len(), 1, "{reports:#?}");
        let report = reports.remove(0);
        let is_break = report.is_break();
        (report, is_break)
    }

    const LOGO: &str =
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#;

    #[test]
    fn an_unknown_token_is_a_break() {
        let (report, is_break) = only_report("[tokens]\nnot-a-token = \"red\"");
        assert_eq!(report, ThemeReport::UnknownToken(ThemeField::Token("not-a-token".into())));
        assert!(is_break);
    }

    #[test]
    fn a_value_of_the_wrong_type_is_a_break() {
        for body in [
            "[tokens]\nprimary = 12",
            "[tokens]\nprimary = \"12px\"",
            "[tokens]\ntoc-indent = \"red\"",
            "[tokens]\ntoc-heading-style = \"slanted\"",
            "[tokens]\ntoc-heading-weight = \"heavy\"",
            "[tokens]\nshadow-pop = \"red\"",
            "[tokens]\nprimary = \"var(--datei-no-such-token)\"",
        ] {
            let (report, is_break) = only_report(body);
            assert!(matches!(report, ThemeReport::WrongType { .. }), "{body}: {report:?}");
            assert!(is_break);
        }
    }

    #[test]
    fn a_malformed_field_is_a_break() {
        for (body, field) in [
            ("tokens = \"red\"", ThemeField::Tokens),
            ("fonts = \"Junicode\"", ThemeField::Fonts),
            ("css = \":::x {}\"", ThemeField::Css),
            ("logo_svg = \"<svg\"", ThemeField::LogoSvg),
            ("colour = \"red\"", ThemeField::Other("colour".into())),
        ] {
            let reports = reports(body);
            let report = reports
                .iter()
                .find(|r| matches!(r, ThemeReport::Malformed { field: f, .. } if *f == field))
                .unwrap_or_else(|| panic!("{body}: {reports:#?}"));
            assert!(report.is_break());
        }
    }

    #[test]
    fn a_font_outside_the_catalog_is_a_break() {
        for body in [
            "fonts = [\"Comic Sans MS\"]",
            "[tokens]\nfont-ui = '\"Comic Sans MS\", sans-serif'",
        ] {
            let (report, is_break) = only_report(body);
            assert!(
                matches!(&report, ThemeReport::FontOutsideCatalog { family, .. } if family == "Comic Sans MS"),
                "{body}: {report:?}"
            );
            assert!(is_break);
        }
    }

    #[test]
    fn an_unknown_part_is_a_break() {
        let (report, is_break) = only_report(r#"css = '[data-datei-part~="no-such-part"] { color: red }'"#);
        assert!(
            matches!(&report, ThemeReport::UnknownPart { part, .. } if part == "no-such-part"),
            "{report:?}"
        );
        assert!(is_break);
    }

    /// A rule every test theme's CSS keeps.
    const KEPT: &str = r#"[data-datei-part~="header"] { color: red }"#;

    /// The CSS a theme serves for `css`, and the reports on it.
    fn served(css: &str) -> (Option<String>, Vec<ThemeReport>) {
        let mut theme = theme("");
        theme.insert("css".into(), css.into());
        let (valid, reports) = validate(&theme);
        (valid.css, reports)
    }

    /// `css` before [`KEPT`] serves what `remaining` before it serves, and
    /// yields exactly one report: a removal of `kind`.
    fn assert_removed(css: &str, kind: Removed, remaining: &str) {
        let (with, reports) = served(&format!("{css}\n{KEPT}"));
        assert!(
            matches!(reports.as_slice(), [ThemeReport::Removed { kind: k, .. }] if *k == kind),
            "{css}: {reports:#?}"
        );
        assert!(reports[0].is_break());
        let (expected, _) = served(&format!("{remaining}\n{KEPT}"));
        assert_eq!(with, expected, "{css}");
    }

    #[test]
    fn each_removed_construct_is_a_break_and_its_rule_or_declaration_goes() {
        for (css, kind, remaining) in [
            ("@import url(\"a.css\");", Removed::Import, ""),
            ("@layer x { :root { color: red } }", Removed::Layer, ""),
            ("@layer x;", Removed::Layer, ""),
            ("@media (max-width: 600px) { :root { color: red } }", Removed::ViewportMedia, ""),
            (":root { background: url(https://example.org/a.png) }", Removed::Url, ":root {}"),
            ("@font-face { font-family: X; src: url(x.woff2) }", Removed::Url, ""),
        ] {
            assert_removed(css, kind, remaining);
        }
    }

    #[test]
    fn a_resource_in_any_spelling_is_removed() {
        for (css, remaining) in [
            (r#":root { --x: URL("https://example.org/a.png") }"#, ":root {}"),
            (r#":root { --x: image-set("https://example.org/a.png" 1x) }"#, ":root {}"),
            (
                r#":root { --x: -webkit-image-set("https://example.org/a.png" 1x) }"#,
                ":root {}",
            ),
            (r#":root { --x: u\72l(https://example.org/a.png) }"#, ":root {}"),
            (
                r#"[data-datei-part~="menu"] { background: image-set("https://example.org/a.png" 1x) }"#,
                r#"[data-datei-part~="menu"] {}"#,
            ),
            (
                "@container (min-width: 1px) { :root { --x: url(https://example.org/a.png) } }",
                "@container (min-width: 1px) { :root {} }",
            ),
        ] {
            assert_removed(css, Removed::Url, remaining);
        }
    }

    #[test]
    fn a_viewport_media_rule_nested_in_another_rule_is_removed() {
        for (css, remaining) in [
            (
                "@container (min-width: 1px) { @media (max-width: 600px) { :root { color: red } } }",
                "@container (min-width: 1px) {}",
            ),
            (
                "@supports (display: grid) { @media (min-width: 600px) { :root { color: red } } }",
                "@supports (display: grid) {}",
            ),
            (
                "@starting-style { @media (orientation: portrait) { :root { color: red } } }",
                "@starting-style {}",
            ),
        ] {
            assert_removed(css, Removed::ViewportMedia, remaining);
        }
    }

    #[test]
    fn a_selector_reaching_into_the_edition_is_a_break_and_its_rule_goes() {
        for css in [
            "tei-p { color: red }",
            ".edition { background: red }",
            r#"[data-datei-part~="menu"], tei-hi { color: red }"#,
            ":is(.edition) a { color: red }",
        ] {
            let (with, reports) = served(&format!("{css}\n{KEPT}"));
            assert!(
                matches!(reports.as_slice(), [ThemeReport::SelectsEdition(_)]),
                "{css}: {reports:#?}"
            );
            assert!(reports[0].is_break());
            assert_eq!(with, served(KEPT).0, "{css}");
        }
    }

    #[test]
    fn a_fingerprint_that_is_no_string_is_a_break() {
        let (report, is_break) = only_report("fingerprint = 1");
        assert_eq!(
            report,
            ThemeReport::WrongType { field: ThemeField::Fingerprint, expected: "fingerprint" }
        );
        assert!(is_break);
    }

    #[test]
    fn a_home_url_with_credentials_is_a_break() {
        let (report, _) = only_report(&format!("home_url = \"https://user:secret@example.org/\"\nlogo_svg = '{LOGO}'"));
        assert!(matches!(report, ThemeReport::NonHttpHomeUrl(_)), "{report:?}");
    }

    #[test]
    fn a_data_url_stays() {
        let mut theme = theme("");
        theme.insert(
            "css".into(),
            r#"[data-datei-part~="header"] { background-image: url("data:image/png;base64,AAAA") }"#.into(),
        );
        let (valid, reports) = validate(&theme);
        assert_eq!(reports, vec![]);
        assert!(valid.css.unwrap().contains("data:image/png"));
    }

    #[test]
    fn an_important_declaration_that_loads_a_resource_is_removed() {
        assert_removed(
            r#"[data-datei-part~="menu"] { background: url(https://example.org/a.png) !important }"#,
            Removed::Url,
            r#"[data-datei-part~="menu"] {}"#,
        );
    }

    #[test]
    fn an_unknown_part_inside_is_not_or_an_equality_is_a_break() {
        for css in [
            r#":is([data-datei-part~="menu"], [data-datei-part~="nope"]) { color: red }"#,
            r#":not([data-datei-part~="nope"]) { color: red }"#,
            r#"[data-datei-part="nope"] { color: red }"#,
        ] {
            let mut theme = theme("");
            theme.insert("css".into(), css.into());
            let (_, reports) = validate(&theme);
            assert!(
                matches!(reports.as_slice(), [ThemeReport::UnknownPart { part, .. }] if part == "nope"),
                "{css}: {reports:#?}"
            );
        }
    }

    #[test]
    fn removed_svg_content_is_a_break() {
        let logo = r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
        let (report, is_break) = only_report(&format!("logo_svg = '{logo}'"));
        assert!(matches!(report, ThemeReport::SvgRemoved(_)), "{report:?}");
        assert!(is_break);
    }

    #[test]
    fn a_home_url_that_is_not_http_is_a_break() {
        let (report, is_break) = only_report(&format!("home_url = \"javascript:alert(1)\"\nlogo_svg = '{LOGO}'"));
        assert_eq!(report, ThemeReport::NonHttpHomeUrl("javascript:alert(1)".into()));
        assert!(is_break);
    }

    #[test]
    fn a_missing_or_different_fingerprint_is_a_break() {
        let (_, missing) = validate(&toml::Table::new());
        assert!(
            matches!(missing.as_slice(), [ThemeReport::FingerprintMissing { .. }]),
            "{missing:?}"
        );
        let (report, is_break) = only_report("fingerprint = \"0000\"");
        assert!(matches!(report, ThemeReport::FingerprintDiffers { .. }), "{report:?}");
        assert!(is_break);
    }

    #[test]
    fn a_selector_outside_the_contract_is_a_note_and_its_rule_stays() {
        let (valid, reports) = validate(&theme("css = '.site-header { color: red }'"));
        assert_eq!(reports, vec![ThemeReport::SelectorOutsideContract(".site-header".into())]);
        assert!(!reports[0].is_break());
        assert!(valid.css.unwrap().contains(".site-header"));
    }

    #[test]
    fn a_home_url_without_a_logo_is_a_note() {
        let (report, is_break) = only_report("home_url = \"https://example.org/\"");
        assert_eq!(report, ThemeReport::HomeUrlWithoutLogo);
        assert!(!is_break);
    }

    #[test]
    fn every_token_default_is_a_value_of_its_type() {
        for token in TOKENS {
            assert!(
                token_value(token.ty, token.default).is_some(),
                "--datei-{}: {} is not a {}",
                token.name,
                token.default,
                token.ty.name()
            );
        }
    }

    #[test]
    fn valid_fields_are_kept_without_a_report() {
        let body = format!(
            r##"
fonts = ["junicode"]
logo_svg = '{LOGO}'
home_url = "https://example.org/edition"
css = '''
[data-datei-part~="menu"] [data-datei-part~="toc-entry"][aria-current]:hover {{ color: var(--datei-primary) }}
[data-datei-part~="toc-group"][data-depth="0"] > :is([data-datei-part~="toc-toggle"], [data-datei-part~="toc-heading"]) {{ font-style: italic }}
@media (prefers-reduced-motion: reduce) {{ :root {{ --x: 0 }} }}
'''

[tokens]
primary = "#7a3b2e"
current = "var(--datei-primary-tint)"
toc-indent = "0.75rem"
toc-heading-weight = 600
toc-heading-style = "italic"
font-ui = '"Roboto Mono", monospace'
shadow-pop = "0 1px 2px rgba(0, 0, 0, 0.2)"
"##
        );
        let (valid, reports) = validate(&theme(&body));
        assert_eq!(reports, vec![]);
        let names: Vec<&str> = valid.tokens.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            [
                "current",
                "font-ui",
                "primary",
                "shadow-pop",
                "toc-heading-style",
                "toc-heading-weight",
                "toc-indent"
            ]
        );
        assert_eq!(valid.fonts, ["Junicode", "Roboto Mono"]);
        assert!(valid.logo_svg.unwrap().contains("<rect"));
        assert_eq!(valid.home_url.as_deref(), Some("https://example.org/edition"));
        let css = valid.css.unwrap();
        assert!(css.contains("prefers-reduced-motion"), "{css}");
        assert!(css.contains(r#"[data-datei-part~="toc-entry"]"#), "{css}");
    }
}
