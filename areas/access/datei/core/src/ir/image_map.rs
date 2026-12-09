//! The image map: a TOML file, in a format DaTEI defines, that says which
//! elements of an edition anchor IIIF images and how each image's address
//! is formed. It is a loaded artefact, like a driving file or a TOC, and
//! its sources may name image tables ([`super::image_table`]).
//!
//! ```toml
//! [[source]]
//! name = "emanus"
//! kind = "iiif_image"
//! iiif_version = 2
//! template = "https://www.e-manuscripta.ch/i3f/v20/{key}"
//! licence = "Public Domain Mark 1.0"
//!
//! [[rule]]
//! name = "pages"
//! selector = "tei-pb[data-corresp]"
//! key = [{ attribute = "corresp", regex = "^emanus:(\\d+)$" }]
//! source = "emanus"
//! role = "facsimile"
//! ```
//!
//! A source's `template` is the IIIF Image API service URL with `{key}`
//! in it, or `{value}` when the source has a table: the value of the
//! table row for the key. The map is DaTEI's own, so a map that breaks
//! the format is refused as a whole: [`parse`] reports every problem it
//! finds, each with the file and line. The edition's TEI is never judged.
//! `docs/src/datei/images.md` describes the format.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use toml::Spanned;

use crate::files::LogicalPath;
use crate::processing::selector_match::{self, ParsedSelector};

/// The longest `regex` a key part may have, and the most memory compiling
/// one may take: a map is operator input.
const MAX_REGEX_LEN: usize = 1000;
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// The elements whose rules default to [`Scope::Milestone`]. They are
/// empty in TEI, so [`Scope::Element`] would govern nothing and is refused.
pub const MILESTONE_ELEMENTS: [&str; 3] = ["cb", "milestone", "pb"];

/// The stream containers a rule names when it names none.
pub const DEFAULT_STREAMS: [&str; 2] = ["note", "teiHeader"];

/// An image map, as [`parse`] accepted it. Every source and rule name is
/// unique, every rule names a source of the map, and fallbacks form no
/// cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageMap {
    /// In declaration order.
    pub sources: Vec<Source>,
    /// In declaration order, the order a node's images are bound in.
    pub rules: Vec<Rule>,
}

/// Where images live and how a key becomes an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub iiif_version: IiifVersion,
    /// The IIIF Image API service URL.
    pub template: UrlTemplate,
    /// The image table: a source with one fills `{value}` from the row of
    /// the key.
    pub table: Option<LogicalPath>,
    pub label: Option<String>,
    pub licence: Option<String>,
    pub permalink: Option<UrlTemplate>,
}

/// The IIIF Image API version of a source's service. It decides the
/// full-image path, which differs between the two (`full/full` in 2,
/// `full/max` in 3), so no `info.json` is needed to form it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IiifVersion {
    V2,
    V3,
}

impl IiifVersion {
    pub fn as_number(self) -> u8 {
        match self {
            IiifVersion::V2 => 2,
            IiifVersion::V3 => 3,
        }
    }

    pub fn from_number(n: i64) -> Option<IiifVersion> {
        match n {
            2 => Some(IiifVersion::V2),
            3 => Some(IiifVersion::V3),
            _ => None,
        }
    }
}

/// Which elements anchor images, and how their key is formed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub name: String,
    /// `tei-{name}`, `tei-{name}[data-{attr}]` or
    /// `tei-{name}[data-{attr}="v"]`.
    pub selector: String,
    /// Concatenated in order; never empty.
    pub key: Vec<KeyPart>,
    /// The name of a source of the same map.
    pub source: String,
    pub role: String,
    pub scope: Scope,
    /// Element names whose content is a stream of its own: a milestone
    /// inside one ends no range outside it.
    pub streams: Vec<String>,
    pub label: Option<String>,
    /// The rule this one stands in for: it binds only to anchors for which
    /// that rule, and every rule that rule stands in for, yields no image.
    pub fallback: Option<String>,
}

/// One part of a key. A `regex` has exactly one capture group, and the
/// part is what that group captured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum KeyPart {
    /// The anchor's attribute `name`, as TEI spells it (`corresp`).
    Attribute { name: String, regex: Option<String> },
    /// The anchor's `xml:id`.
    XmlId { regex: Option<String> },
    /// The attribute `attribute` of the nearest ancestor `selector` matches.
    Ancestor { selector: String, attribute: String, regex: Option<String> },
    /// Literal text.
    Text(String),
}

/// What an anchor's images govern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// From the anchor up to the next element of its name in its stream.
    Milestone,
    /// The anchor's subtree.
    Element,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Milestone => "milestone",
            Scope::Element => "element",
        }
    }

    pub fn from_name(name: &str) -> Option<Scope> {
        match name {
            "milestone" => Some(Scope::Milestone),
            "element" => Some(Scope::Element),
            _ => None,
        }
    }
}

/// An `https` URL with `{key}` or `{value}` placeholders after its host,
/// so every URL it makes is on the template's host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlTemplate {
    text: String,
    host: String,
}

/// The characters a key or value keeps when it fills a template: RFC 3986's
/// unreserved ones. Everything else is percent-encoded, `/` included, so a
/// filled value stays one path segment.
const FILL: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

impl UrlTemplate {
    /// `text` as a template whose placeholders are among `allowed`.
    pub fn new(text: &str, allowed: &[Placeholder]) -> Result<UrlTemplate, Problem> {
        if !text.starts_with("https://") {
            return Err(Problem::NotHttps);
        }
        if let Some(c) = text
            .chars()
            .find(|c| c.is_whitespace() || c.is_control() || "\"'<>\\^`|".contains(*c))
        {
            return Err(Problem::TemplateCharacter(c));
        }
        let placeholders = placeholders(text)?;
        if let Some(p) = placeholders.iter().map(|(_, p)| *p).find(|p| !allowed.contains(p)) {
            return Err(Problem::PlaceholderWithoutTable(p));
        }
        let literal = placeholders.iter().rev().fold(text.to_string(), |mut s, (range, _)| {
            s.replace_range(range.clone(), "x");
            s
        });
        let url = url::Url::parse(&literal).map_err(|e| Problem::NotAUrl(e.to_string()))?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Problem::Userinfo);
        }
        let host = url.host_str().ok_or(Problem::HostNotFixed)?.to_string();
        let authority_end = text["https://".len()..]
            .find('/')
            .map(|i| i + "https://".len())
            .ok_or(Problem::HostNotFixed)?;
        if placeholders.iter().any(|(range, _)| range.start < authority_end) {
            return Err(Problem::HostNotFixed);
        }
        Ok(UrlTemplate { text: text.to_string(), host })
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The host every URL of this template is on.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Whether `placeholder` occurs in the template.
    pub fn uses(&self, placeholder: Placeholder) -> bool {
        self.text.contains(placeholder.as_str())
    }

    /// The URL for `key`, and for `value` when the template's source has a
    /// table, both percent-encoded. Neither may be [`only_dots`]: a URL
    /// parser reads `.`, `..` and their `%2E` spellings as path steps.
    pub fn fill(&self, key: &str, value: Option<&str>) -> String {
        let key = utf8_percent_encode(key, FILL).to_string();
        let value = utf8_percent_encode(value.unwrap_or(""), FILL).to_string();
        self.text
            .replace(Placeholder::Key.as_str(), &key)
            .replace(Placeholder::Value.as_str(), &value)
    }
}

/// Whether `text` is one or more dots and nothing else, so that filling a
/// template with it could step out of the template's path.
pub fn only_dots(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b == b'.')
}

/// A placeholder of a [`UrlTemplate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placeholder {
    Key,
    Value,
}

impl Placeholder {
    /// The placeholders a source's templates may use; the last is the one its
    /// `template` must use.
    pub fn of_source(has_table: bool) -> &'static [Placeholder] {
        if has_table {
            &[Placeholder::Key, Placeholder::Value]
        } else {
            &[Placeholder::Key]
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Placeholder::Key => "{key}",
            Placeholder::Value => "{value}",
        }
    }
}

fn placeholders(text: &str) -> Result<Vec<(Range<usize>, Placeholder)>, Problem> {
    let mut out = Vec::new();
    let mut rest = 0;
    while let Some(open) = text[rest..].find('{').map(|i| i + rest) {
        let close = text[open..]
            .find('}')
            .map(|i| i + open + 1)
            .ok_or_else(|| Problem::UnknownPlaceholder(text[open..].to_string()))?;
        let placeholder = match &text[open..close] {
            "{key}" => Placeholder::Key,
            "{value}" => Placeholder::Value,
            other => return Err(Problem::UnknownPlaceholder(other.to_string())),
        };
        out.push((open..close, placeholder));
        rest = close;
    }
    if text[rest..].contains('}') {
        return Err(Problem::UnknownPlaceholder("}".into()));
    }
    Ok(out)
}

/// One problem of an image map or an image table, where it is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{file}, line {line}: {problem}")]
pub struct ImageMapError {
    /// The file's logical path.
    pub file: String,
    /// 1-based.
    pub line: usize,
    pub problem: Problem,
}

/// Every problem found in an image map and its tables, in file and line
/// order. Never empty.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", list(.0))]
pub struct ImageMapErrors(pub Vec<ImageMapError>);

fn list(errors: &[ImageMapError]) -> String {
    errors.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
}

/// What is wrong.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    /// The TOML is malformed, a key is unknown or missing, or a value has
    /// the wrong type.
    #[error("{0}")]
    Toml(String),
    #[error("the source name `{name}` is used before, on line {first_line}")]
    DuplicateSource { name: String, first_line: usize },
    #[error("the rule name `{name}` is used before, on line {first_line}")]
    DuplicateRule { name: String, first_line: usize },
    #[error("`{0}` is empty")]
    Empty(&'static str),
    #[error("the kind `{0}` is not one DaTEI knows; the only kind is `iiif_image`")]
    UnknownKind(String),
    #[error("iiif_version is {0}; it is 2 or 3")]
    IiifVersion(i64),
    #[error("the template is not a URL: {0}")]
    NotAUrl(String),
    #[error("the URL is not https")]
    NotHttps,
    #[error("the URL holds {0:?}, which a URL template may not")]
    TemplateCharacter(char),
    #[error("the URL holds a user name or password")]
    Userinfo,
    #[error("the host is not fixed: a placeholder before the path could put a URL on another host")]
    HostNotFixed,
    #[error("`{0}` is not a placeholder; the placeholders are {{key}} and {{value}}")]
    UnknownPlaceholder(String),
    #[error("{} needs a source with a table", .0.as_str())]
    PlaceholderWithoutTable(Placeholder),
    #[error("the template has no {}", .0.as_str())]
    MissingPlaceholder(Placeholder),
    #[error("the template is the service URL, without `/info.json`")]
    InfoJson,
    #[error("the table path `{path}` is not a logical path: {reason}")]
    TablePath { path: String, reason: String },
    #[error("the table `{0}` is not in the file layout")]
    TableNotInLayout(String),
    #[error("the file layout lists the table `{path}` as role `{role}`, not `image-table`")]
    TableWrongRole { path: String, role: String },
    #[error("the selector `{selector}`: {reason}")]
    Selector { selector: String, reason: String },
    #[error("the key has no parts")]
    EmptyKey,
    #[error("a key part is one of `attribute`, `xml_id = true`, `ancestor` with `attribute`, or `text`")]
    KeyPartShape,
    #[error("`regex` applies to a part that reads a value: `attribute`, `xml_id` or `ancestor`")]
    RegexOnText,
    #[error("the attribute name `{0}` is not a bare attribute name, such as `corresp`")]
    AttributeName(String),
    #[error("the regex `{regex}`: {reason}")]
    Regex { regex: String, reason: String },
    #[error("the regex `{regex}` has {groups} capture groups; it needs exactly one")]
    RegexGroups { regex: String, groups: usize },
    #[error("the rule names the source `{0}`, which the map does not have")]
    UnknownSource(String),
    #[error("the scope `{0}` is not `milestone` or `element`")]
    UnknownScope(String),
    #[error("`<{0}>` is empty, so `scope = \"element\"` would govern nothing")]
    ElementScopeOnMilestone(String),
    #[error("the stream container `{0}` is not an element name")]
    StreamName(String),
    #[error("the fallback names the rule `{0}`, which the map does not have")]
    FallbackMissing(String),
    #[error("the fallbacks form a cycle: {}", .0.join(" → "))]
    FallbackCycle(Vec<String>),
    // ----- image tables
    #[error("the table starts with a byte-order mark; it is UTF-8 without one")]
    ByteOrderMark,
    #[error("the header is `{0}`; it is exactly `key,value` or `key,value,label`")]
    Header(String),
    #[error("the record has {found} fields; the header has {expected}")]
    FieldCount { found: usize, expected: usize },
    #[error("a quote inside a field that does not start with one")]
    StrayQuote,
    #[error("text after a field's closing quote")]
    AfterQuote,
    #[error("a quoted field is not closed")]
    UnclosedQuote,
    #[error("a blank line")]
    BlankLine,
    #[error("a carriage return that does not end a line")]
    BareCarriageReturn,
    #[error("the {0} is empty")]
    EmptyField(&'static str),
    #[error("the {0} `{1}` is only dots, which a URL reads as a path step")]
    OnlyDots(&'static str, String),
    #[error("the row repeats key `{key}` and value `{value}` of line {first_line}")]
    DuplicateRow { key: String, value: String, first_line: usize },
}

// ===== Parsing ==========================================================

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMap {
    #[serde(default)]
    source: Vec<RawSource>,
    #[serde(default)]
    rule: Vec<RawRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSource {
    name: Spanned<String>,
    kind: Spanned<String>,
    iiif_version: Spanned<i64>,
    template: Spanned<String>,
    table: Option<Spanned<String>>,
    label: Option<String>,
    licence: Option<String>,
    permalink: Option<Spanned<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    name: Spanned<String>,
    selector: Spanned<String>,
    key: Spanned<Vec<Spanned<RawKeyPart>>>,
    source: Spanned<String>,
    role: Spanned<String>,
    scope: Option<Spanned<String>>,
    streams: Option<Spanned<Vec<String>>>,
    label: Option<String>,
    fallback: Option<Spanned<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawKeyPart {
    attribute: Option<String>,
    regex: Option<String>,
    xml_id: Option<bool>,
    ancestor: Option<String>,
    text: Option<String>,
}

/// Collects problems with their lines.
struct Problems<'a> {
    file: &'a str,
    text: &'a str,
    found: Vec<ImageMapError>,
}

impl Problems<'_> {
    fn at(&mut self, span: Range<usize>, problem: Problem) {
        let line = line_of(self.text, span.start);
        self.found.push(ImageMapError { file: self.file.to_string(), line, problem });
    }
}

/// The 1-based line of byte `offset` in `text`.
fn line_of(text: &str, offset: usize) -> usize {
    text.as_bytes()[..offset.min(text.len())]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
        + 1
}

/// Reads the image map `text` of the file `file`. `table_problem` answers,
/// for a table path a source names, why the project cannot read it as an
/// image table, if it cannot.
pub fn parse(
    file: &str,
    text: &str,
    table_problem: impl Fn(&LogicalPath) -> Option<Problem>,
) -> Result<ImageMap, ImageMapErrors> {
    let mut problems = Problems { file, text, found: Vec::new() };
    let raw: RawMap = match toml::from_str(text) {
        Ok(raw) => raw,
        Err(e) => {
            problems.at(e.span().unwrap_or(0..0), Problem::Toml(e.message().to_string()));
            return Err(ImageMapErrors(problems.found));
        }
    };

    let mut source_lines: HashMap<String, usize> = HashMap::new();
    let mut sources = Vec::new();
    for raw in raw.source {
        let name_line = line_of(text, raw.name.span().start);
        if let Some(&first_line) = source_lines.get(raw.name.get_ref()) {
            let name = raw.name.get_ref().clone();
            problems.at(raw.name.span(), Problem::DuplicateSource { name, first_line });
        } else {
            source_lines.insert(raw.name.get_ref().clone(), name_line);
        }
        if let Some(source) = source(raw, &mut problems, &table_problem) {
            sources.push(source);
        }
    }

    let rule_names: HashSet<&str> = raw.rule.iter().map(|r| r.name.get_ref().as_str()).collect();
    let mut rule_lines: HashMap<String, usize> = HashMap::new();
    let mut rules = Vec::new();
    for raw in &raw.rule {
        if let Some(&first_line) = rule_lines.get(raw.name.get_ref()) {
            let name = raw.name.get_ref().clone();
            problems.at(raw.name.span(), Problem::DuplicateRule { name, first_line });
        } else {
            rule_lines.insert(raw.name.get_ref().clone(), line_of(text, raw.name.span().start));
        }
        if !source_lines.contains_key(raw.source.get_ref()) {
            problems.at(raw.source.span(), Problem::UnknownSource(raw.source.get_ref().clone()));
        }
        if let Some(fallback) = &raw.fallback {
            if !rule_names.contains(fallback.get_ref().as_str()) {
                problems.at(fallback.span(), Problem::FallbackMissing(fallback.get_ref().clone()));
            }
        }
        if let Some(rule) = rule(raw, &mut problems) {
            rules.push(rule);
        }
    }
    fallback_cycles(&raw.rule, &mut problems);

    if problems.found.is_empty() {
        Ok(ImageMap { sources, rules })
    } else {
        problems.found.sort_by_key(|e| e.line);
        Err(ImageMapErrors(problems.found))
    }
}

fn non_empty(value: &Spanned<String>, field: &'static str, problems: &mut Problems<'_>) -> bool {
    let ok = !value.get_ref().trim().is_empty();
    if !ok {
        problems.at(value.span(), Problem::Empty(field));
    }
    ok
}

fn source(
    raw: RawSource,
    problems: &mut Problems<'_>,
    table_problem: &impl Fn(&LogicalPath) -> Option<Problem>,
) -> Option<Source> {
    let before = problems.found.len();
    non_empty(&raw.name, "name", problems);
    if raw.kind.get_ref() != "iiif_image" {
        problems.at(raw.kind.span(), Problem::UnknownKind(raw.kind.get_ref().clone()));
    }
    let iiif_version = IiifVersion::from_number(*raw.iiif_version.get_ref());
    if iiif_version.is_none() {
        problems.at(raw.iiif_version.span(), Problem::IiifVersion(*raw.iiif_version.get_ref()));
    }
    let table = raw.table.as_ref().and_then(|t| match LogicalPath::new(t.get_ref()) {
        Err(e) => {
            let reason = crate::files::LayoutError::from(e).to_string();
            problems.at(t.span(), Problem::TablePath { path: t.get_ref().clone(), reason });
            None
        }
        Ok(path) => {
            if let Some(problem) = table_problem(&path) {
                problems.at(t.span(), problem);
            }
            Some(path)
        }
    });
    let allowed = Placeholder::of_source(raw.table.is_some());
    let needed = allowed[allowed.len() - 1];
    let template = url_template(&raw.template, allowed, problems).and_then(|t| {
        if !t.uses(needed) {
            problems.at(raw.template.span(), Problem::MissingPlaceholder(needed));
            return None;
        }
        if t.as_str().trim_end_matches('/').ends_with("/info.json") {
            problems.at(raw.template.span(), Problem::InfoJson);
            return None;
        }
        Some(t)
    });
    let permalink = raw.permalink.as_ref().map(|p| url_template(p, allowed, problems));
    if problems.found.len() > before {
        return None;
    }
    Some(Source {
        name: raw.name.into_inner(),
        iiif_version: iiif_version?,
        template: template?,
        table,
        label: raw.label,
        licence: raw.licence,
        permalink: permalink.flatten(),
    })
}

fn url_template(raw: &Spanned<String>, allowed: &[Placeholder], problems: &mut Problems<'_>) -> Option<UrlTemplate> {
    UrlTemplate::new(raw.get_ref(), allowed)
        .map_err(|problem| problems.at(raw.span(), problem))
        .ok()
}

fn rule(raw: &RawRule, problems: &mut Problems<'_>) -> Option<Rule> {
    let before = problems.found.len();
    non_empty(&raw.name, "name", problems);
    non_empty(&raw.role, "role", problems);
    let element = selector(raw.selector.get_ref(), raw.selector.span(), problems);
    let key = raw
        .key
        .get_ref()
        .iter()
        .filter_map(|part| key_part(part, problems))
        .collect::<Vec<_>>();
    if raw.key.get_ref().is_empty() {
        problems.at(raw.key.span(), Problem::EmptyKey);
    }
    let milestone_like = element
        .as_deref()
        .is_some_and(|e| MILESTONE_ELEMENTS.iter().any(|m| m.eq_ignore_ascii_case(e)));
    let scope = match &raw.scope {
        None if milestone_like => Some(Scope::Milestone),
        None => Some(Scope::Element),
        Some(s) => match Scope::from_name(s.get_ref()) {
            None => {
                problems.at(s.span(), Problem::UnknownScope(s.get_ref().clone()));
                None
            }
            Some(Scope::Element) if milestone_like => {
                let element = element.clone().unwrap_or_default();
                problems.at(s.span(), Problem::ElementScopeOnMilestone(element));
                None
            }
            Some(scope) => Some(scope),
        },
    };
    let streams = match &raw.streams {
        None => DEFAULT_STREAMS.iter().map(ToString::to_string).collect(),
        Some(streams) => {
            for name in streams.get_ref() {
                if name.is_empty() || name.contains(|c: char| c.is_whitespace() || "[]<>.#=\"'".contains(c)) {
                    problems.at(streams.span(), Problem::StreamName(name.clone()));
                }
            }
            streams.get_ref().clone()
        }
    };
    if problems.found.len() > before {
        return None;
    }
    Some(Rule {
        name: raw.name.get_ref().clone(),
        selector: raw.selector.get_ref().clone(),
        key,
        source: raw.source.get_ref().clone(),
        role: raw.role.get_ref().clone(),
        scope: scope?,
        streams,
        label: raw.label.clone(),
        fallback: raw.fallback.as_ref().map(|f| f.get_ref().clone()),
    })
}

/// The element name of a selector in the image map's subset, which is
/// selector_match's without its marker-class forms.
fn selector(text: &str, span: Range<usize>, problems: &mut Problems<'_>) -> Option<String> {
    let at = |reason: String| Problem::Selector { selector: text.to_string(), reason };
    match selector_match::parse(text) {
        Err(e) => {
            problems.at(span, at(e.to_string()));
            None
        }
        Ok(ParsedSelector::Markers { .. }) => {
            problems.at(span, at("marker classes do not select anchors".into()));
            None
        }
        Ok(parsed) => Some(parsed.element().to_string()),
    }
}

fn key_part(raw: &Spanned<RawKeyPart>, problems: &mut Problems<'_>) -> Option<KeyPart> {
    let span = raw.span();
    let part = raw.get_ref();
    let shape = (&part.attribute, part.xml_id, &part.ancestor, &part.text);
    let before = problems.found.len();
    let attribute_name = |name: &str, problems: &mut Problems<'_>| {
        if name.is_empty()
            || name.starts_with('@')
            || name.contains(|c: char| c.is_whitespace() || "[]=\"'".contains(c))
        {
            problems.at(span.clone(), Problem::AttributeName(name.to_string()));
        }
    };
    let regex = part.regex.clone();
    let built = match shape {
        (Some(name), None, None, None) => {
            attribute_name(name, problems);
            Some(KeyPart::Attribute { name: name.clone(), regex })
        }
        (None, Some(true), None, None) => Some(KeyPart::XmlId { regex }),
        (Some(attribute), None, Some(ancestor), None) => {
            attribute_name(attribute, problems);
            selector(ancestor, span.clone(), problems);
            Some(KeyPart::Ancestor {
                selector: ancestor.clone(),
                attribute: attribute.clone(),
                regex,
            })
        }
        (None, None, None, Some(text)) => {
            if part.regex.is_some() {
                problems.at(span.clone(), Problem::RegexOnText);
            }
            Some(KeyPart::Text(text.clone()))
        }
        _ => {
            problems.at(span.clone(), Problem::KeyPartShape);
            None
        }
    };
    if let Some(pattern) = &part.regex {
        match key_regex(pattern) {
            Err(reason) => problems.at(span.clone(), Problem::Regex { regex: pattern.clone(), reason }),
            Ok(re) if re.captures_len() != 2 => problems.at(
                span,
                Problem::RegexGroups { regex: pattern.clone(), groups: re.captures_len() - 1 },
            ),
            Ok(_) => {}
        }
    }
    if problems.found.len() > before {
        return None;
    }
    built
}

/// A key part's `regex`, compiled with the limits [`parse`] holds it to.
pub fn key_regex(pattern: &str) -> Result<regex::Regex, String> {
    if pattern.len() > MAX_REGEX_LEN {
        return Err(format!("it is longer than {MAX_REGEX_LEN} bytes"));
    }
    regex::RegexBuilder::new(pattern)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_SIZE_LIMIT)
        .build()
        .map_err(|e| e.to_string())
}

/// Reports each fallback cycle once, at the first of its rules.
fn fallback_cycles(rules: &[RawRule], problems: &mut Problems<'_>) {
    let index: HashMap<&str, usize> = rules
        .iter()
        .enumerate()
        .rev()
        .map(|(i, r)| (r.name.get_ref().as_str(), i))
        .collect();
    let next = |i: usize| {
        rules[i]
            .fallback
            .as_ref()
            .and_then(|f| index.get(f.get_ref().as_str()).copied())
    };
    for start in 0..rules.len() {
        let mut cycle = vec![start];
        while let Some(n) = next(cycle[cycle.len() - 1]) {
            if n == start {
                cycle.push(start);
                let names = cycle.iter().map(|&i| rules[i].name.get_ref().clone()).collect();
                problems.at(rules[start].name.span(), Problem::FallbackCycle(names));
                break;
            }
            if n < start || cycle.contains(&n) {
                break;
            }
            cycle.push(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(text: &str) -> ImageMap {
        parse("images.toml", text, |_| None).expect("the map parses")
    }

    fn problems(text: &str) -> Vec<(usize, Problem)> {
        parse("images.toml", text, |_| None)
            .expect_err("the map is refused")
            .0
            .into_iter()
            .map(|e| (e.line, e.problem))
            .collect()
    }

    const SOURCE: &str = r#"
[[source]]
name = "s"
kind = "iiif_image"
iiif_version = 3
template = "https://iiif.invalid/iiif/3/{key}"
"#;

    fn rule(body: &str) -> String {
        format!("{SOURCE}\n[[rule]]\nname = \"r\"\nsource = \"s\"\nrole = \"facsimile\"\n{body}\n")
    }

    #[test]
    fn test_parse_keller_shape_reads_every_field() {
        let map = ok(&rule(
            "selector = \"tei-pb[data-corresp]\"\nkey = [{ attribute = \"corresp\", regex = \"^emanus:(\\\\d+)$\" }]",
        ));
        assert_eq!(map.sources[0].iiif_version, IiifVersion::V3);
        assert_eq!(map.sources[0].template.host(), "iiif.invalid");
        let r = &map.rules[0];
        assert_eq!(r.scope, Scope::Milestone, "a pb defaults to milestone scope");
        assert_eq!(r.streams, vec!["note".to_string(), "teiHeader".to_string()]);
        assert_eq!(
            r.key,
            vec![KeyPart::Attribute {
                name: "corresp".into(),
                regex: Some("^emanus:(\\d+)$".into())
            }]
        );
    }

    #[test]
    fn test_parse_other_element_defaults_to_element_scope() {
        let map = ok(&rule("selector = \"tei-figure\"\nkey = [{ xml_id = true }]"));
        assert_eq!(map.rules[0].scope, Scope::Element);
    }

    #[test]
    fn test_parse_every_key_part_kind() {
        let map = ok(&rule(
            "selector = \"tei-pb\"\nkey = [{ ancestor = \"tei-div[data-type=\\\"ms\\\"]\", attribute = \"n\" }, \
             { text = \"_\" }, { xml_id = true }, { attribute = \"n\" }]",
        ));
        assert_eq!(map.rules[0].key.len(), 4);
        assert!(matches!(&map.rules[0].key[0], KeyPart::Ancestor { attribute, .. } if attribute == "n"));
        assert_eq!(map.rules[0].key[1], KeyPart::Text("_".into()));
    }

    #[test]
    fn test_fill_percent_encodes_the_key() {
        let t = UrlTemplate::new("https://iiif.invalid/iiif/3/{key}", &[Placeholder::Key]).unwrap();
        assert_eq!(t.fill("a b/ü", None), "https://iiif.invalid/iiif/3/a%20b%2F%C3%BC");
    }

    #[test]
    fn test_template_refuses_quotes_whitespace_and_userinfo() {
        let new = |t: &str| UrlTemplate::new(t, &[Placeholder::Key]);
        assert_eq!(new("https://iiif.invalid/x\"y/{key}"), Err(Problem::TemplateCharacter('"')));
        assert_eq!(new("https://iiif.invalid/a b/{key}"), Err(Problem::TemplateCharacter(' ')));
        assert_eq!(new("https://u:p@iiif.invalid/{key}"), Err(Problem::Userinfo));
    }

    #[test]
    fn test_parse_unknown_key_names_its_line() {
        let text = format!("{SOURCE}colour = \"red\"\n");
        let found = problems(&text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, 7);
        assert!(matches!(&found[0].1, Problem::Toml(m) if m.contains("colour")), "{found:?}");
    }

    #[test]
    fn test_parse_collects_every_problem() {
        let text = "[[source]]\nname = \"s\"\nkind = \"iiif_image\"\niiif_version = 4\ntemplate = \"http://iiif.invalid/{key}\"\n\n\
                    [[rule]]\nname = \"r\"\nselector = \"tei-pb\"\nkey = []\nsource = \"t\"\nrole = \"x\"\n";
        let found = problems(text);
        assert_eq!(
            found,
            vec![
                (4, Problem::IiifVersion(4)),
                (5, Problem::NotHttps),
                (10, Problem::EmptyKey),
                (11, Problem::UnknownSource("t".into())),
            ]
        );
    }

    #[test]
    fn test_parse_template_with_placeholder_in_host_is_refused() {
        let text = SOURCE.replace("https://iiif.invalid/iiif/3/{key}", "https://{key}.invalid/iiif");
        assert_eq!(problems(&text), vec![(6, Problem::HostNotFixed)]);
    }

    #[test]
    fn test_parse_value_needs_a_table() {
        let text = SOURCE.replace("{key}", "{value}");
        assert_eq!(problems(&text), vec![(6, Problem::PlaceholderWithoutTable(Placeholder::Value))]);
    }

    #[test]
    fn test_parse_table_problem_is_reported_at_the_table_line() {
        let text = SOURCE.replace("{key}", "{value}") + "table = \"t.csv\"\n";
        let errors = parse("images.toml", &text, |p| Some(Problem::TableNotInLayout(p.to_string()))).unwrap_err();
        assert_eq!(errors.0[0].line, 7);
        assert_eq!(errors.0[0].problem, Problem::TableNotInLayout("t.csv".into()));
    }

    #[test]
    fn test_parse_regex_needs_exactly_one_group() {
        let found = problems(&rule(
            "selector = \"tei-pb\"\nkey = [{ attribute = \"n\", regex = \"(a)(b)\" }]",
        ));
        assert_eq!(found[0].1, Problem::RegexGroups { regex: "(a)(b)".into(), groups: 2 });
    }

    #[test]
    fn test_parse_fallback_cycle_names_the_rules() {
        let text = format!(
            "{SOURCE}\n[[rule]]\nname = \"a\"\nselector = \"tei-pb\"\nkey = [{{ xml_id = true }}]\nsource = \"s\"\n\
             role = \"f\"\nfallback = \"b\"\n\n[[rule]]\nname = \"b\"\nselector = \"tei-pb\"\nkey = [{{ xml_id = true }}]\n\
             source = \"s\"\nrole = \"f\"\nfallback = \"a\"\n"
        );
        let found = problems(&text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].1, Problem::FallbackCycle(vec!["a".into(), "b".into(), "a".into()]));
    }

    #[test]
    fn test_parse_self_fallback_and_a_tail_into_a_cycle_are_each_reported_once() {
        let r = |name: &str, fallback: &str| {
            format!(
                "\n[[rule]]\nname = \"{name}\"\nselector = \"tei-pb\"\nkey = [{{ xml_id = true }}]\nsource = \"s\"\n\
                 role = \"f\"\nfallback = \"{fallback}\"\n"
            )
        };
        let text = format!("{SOURCE}{}{}{}", r("x", "a"), r("a", "a"), r("b", "x"));
        let cycles: Vec<Problem> = problems(&text).into_iter().map(|(_, p)| p).collect();
        assert_eq!(cycles, vec![Problem::FallbackCycle(vec!["a".into(), "a".into()])]);
    }

    #[test]
    fn test_parse_over_long_regex_is_refused() {
        let pattern = format!("({})", "a".repeat(MAX_REGEX_LEN));
        let found = problems(&rule(&format!(
            "selector = \"tei-pb\"\nkey = [{{ attribute = \"n\", regex = \"{pattern}\" }}]"
        )));
        assert!(
            matches!(&found[0].1, Problem::Regex { reason, .. } if reason.contains("longer")),
            "{found:?}"
        );
    }

    #[test]
    fn test_parse_element_scope_on_pb_is_refused() {
        let found = problems(&rule("selector = \"tei-pb\"\nkey = [{ xml_id = true }]\nscope = \"element\""));
        assert_eq!(found[0].1, Problem::ElementScopeOnMilestone("pb".into()));
    }
}
