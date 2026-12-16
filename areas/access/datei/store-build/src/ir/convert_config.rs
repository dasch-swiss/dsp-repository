//! Configuration converter: brings a configuration document to format 15
//! in up to five steps, run in order in one call. The whitespace rule step
//! changes nothing in a format 11 document, and the whitespace
//! configuration step nothing in a format 12 one. At schema 66 a format 9
//! or 10 document gets both whitespace steps and the stamp; at schema 66
//! or 67 a format 11 document gets the whitespace configuration step and
//! the stamp; at schema 67 to 69 a format 12 document, and at schema 70
//! a format 13 or 14 one, gets the stamp.
//!
//! **Text from an attribute (every format below 15).** A view's
//! `text.from_attribute` rules (`[{element, attribute}]`) are lifted into
//! realisations. Each distinct element and attribute pair, across all
//! views, becomes one project realisation with one value place, named
//! `{element}-{attribute}` lowercased with every other character as `-`
//! (a name another realisation holds gets `-2`, `-3`, ...). In each view
//! that had the pair, `view.realisation` gets
//! `{"<name>": {"level": "<attribute>", "substitute": true}}`, merged with
//! the entries the view already has, and the old key is dropped. The
//! realisations made are reported in [`Conversion::Rewritten`].
//!
//! **Search profile (every format below 15).** The profile's `normalized_from`
//! and its rule kinds `variants` and `optional` are lifted into realisations
//! and removed. A rule with `normalized_from` gives a value place
//! `{element}/@{attribute}`, in the realisation `{element}-{attribute}` the
//! `text.from_attribute` step makes for the same pair, else in a new one.
//! A `variants` rule gives pair places: the rule's child roles that name
//! two or more `reading` children give one place with those forms, else the
//! TEI pairs of the element (`choice`: `sic|corr`, `abbr|expan`,
//! `orig|reg`; `subst`: `del|add`; `app`: `lem|rdg`); an element with
//! neither is a leftover. An `optional` rule gives an optional place. Each
//! place is its own realisation, named as the TEI default declaration names
//! it, else `{element}-{forms}` or `{element}-optional`; a place another
//! realisation already declares is not made twice. The rule keeps its
//! `trim`, `inner_whitespace`, `qualifier` and `omit` children, with kind
//! `join` where it had `variants` or `optional`; a rule left with nothing
//! but its element and predicates is dropped. A rule's `attr` and `ancestor`
//! predicates do not carry over to a place: the place applies wherever the
//! element occurs, and the rule is reported as a leftover. A document with
//! no stored profile lifts nothing: the TEI default declaration applies. One
//! that gets realisations from `text.from_attribute` and no profile also
//! gets the TEI default declaration's realisations, which a stored
//! declaration would otherwise replace.
//!
//! **Index-page keys (every format below 14).** The step drops
//! `project.indexes`, every `project.header` entry naming an `index`, and
//! every `views[].config` entry with the key `occurrences.index`; format 14
//! has none of them. A header left with no entry is the default header.
//!
//! **Whitespace configuration (every format below 12).**
//! `project.whitespace_config` loses its `mode` and gets
//! `honour_xml_space = true` when it has none: load follows TEI P5's
//! whitespace model, honouring `xml:space`, whichever mode the document
//! named.
//!
//! **Whitespace rules (every format below 11).** Inside each view's
//! `whitespace.rules` JSON, a rule's `unless_next` object becomes a list
//! of one condition; a list stays as it is.
//!
//! **Names (formats 6 and 7).** A document that carries the `cpe-`/`cpc-`
//! and un-prefixed edition names gets the `tei-` and `datei-` names. It
//! rewrites exactly these texts: every `views[].edited_styles[].selector`,
//! and inside `views[].config[]` the values of `whitespace.rules` and
//! `links.references` (JSON; only the selector fields) and
//! `view.column_control_css` (CSS). A `views[].edited_styles[].css_body`
//! gets the custom-property renames only; its class and element names stay
//! as written. Each text is scanned with [`css_tokens`]; the first
//! matching rule of [`RULES`] applies to each whole token,
//! case-sensitively. The rule table is the only place that knows the old
//! names; the new ones come from `crate::prefix`.
//!
//! **Paths (format 8, and 6 and 7 after the names).** Every path becomes
//! logical, relative to the edition's root, by dropping one leading
//! directory name from these fields: `views[].files[].original_path`,
//! `views[].split[].original_path`, `views[].chunks[].original_path`,
//! `views[].tables[].files.paths[]` and `project.registers[].file`. The name is the first segment
//! every path shares, or the one the caller gives. A path that is not a
//! [`LogicalPath`] afterwards is refused. Each `views[].chunks[].durable_id`
//! gets the file token of its chunk's path; its body is kept.
//!
//! The converter edits the document with `toml_edit`, so comments, key
//! order and layout survive and only the rewritten strings change.

use serde_json::Value as Json;
use toml_edit::{DocumentMut, Item, TableLike, Value};

use super::config_doc::{ConfigDoc, CONFIG_FORMAT_VERSION};
use super::durable_id::{self, IdBody};
use super::error::IrError;
use super::page_setup::name_error;
use super::schema::SCHEMA_VERSION;
use super::view_config::ViewConfigKey;
use crate::config::realisation::{PlaceKind, XmlName, ALL, NONE_LEVEL, TEXT_LEVEL};
use crate::files::LogicalPath;
use crate::prefix::{
    css_tokens, Token, TokenKind, BEHAVIOUR_PREFIX, DATEI_PREFIX, DRIVEN_CLASS, DRIVEN_PREFIX, DRIVEN_VAR_PREFIX,
    FOREIGN_PREFIX, GRID_CELL_CLASS, GRID_CELL_PREFIX, GRID_CLASS, HIGHLIGHT_CLASS, LABEL_CLASS, LEVEL_PREFIX,
    LINK_ENTITY_CLASS, NO_PREFIX, SEARCH_HIT_APPROXIMATE_CLASS, SEARCH_HIT_CLASS, SLOT_CLASS_PREFIX, TABLE_CLASS,
    TABLE_PREFIX, TEI_PREFIX, THEME_VAR_PREFIX,
};

/// What converting a document produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conversion {
    /// The document is already in the current format and schema.
    Unchanged,
    /// The converted document text.
    Rewritten {
        text: String,
        /// How many tokens changed.
        rewritten: usize,
        /// The directory name dropped from the front of every path, if any.
        stripped: Option<String>,
        /// How many path values lost it.
        stripped_paths: usize,
        /// Old-looking tokens the rewrite did not change, and strings that
        /// still hold the stripped name followed by `/` where a path starts.
        leftovers: Vec<Leftover>,
        /// The value realisations made from `text.from_attribute` rules and
        /// the profile's `normalized_from`.
        realisations: Vec<CreatedRealisation>,
        /// The pair and optional realisations made from the profile's
        /// `variants` and `optional` rules.
        places: Vec<CreatedPlace>,
    },
}

/// A value realisation the converter made from `text.from_attribute` rules
/// or a profile's `normalized_from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedRealisation {
    pub name: String,
    pub element: String,
    pub attribute: String,
    /// The views that substitute it.
    pub views: Vec<String>,
}

/// A realisation the converter made from a profile's `variants` or
/// `optional` rule, or from the TEI default declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedPlace {
    pub name: String,
    pub element: String,
    /// The forms of a pair place; empty for an optional place.
    pub forms: Vec<String>,
}

/// An old-looking token, or a string still holding the stripped
/// directory name, in a converted document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    /// Where the token sits, e.g. `views[reading].edited_styles[0].selector`.
    pub location: String,
    /// The token, or the whole string that holds the directory name.
    pub token: String,
}

/// Where a rule looks for its token.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// A custom property (`--…`).
    CustomProperty,
    /// Directly after a `.`.
    Class,
    /// Anywhere.
    Any,
}

/// Whether a rule matches a whole token or the start of one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Exact,
    /// The rest after `from` must not be empty.
    Prefix,
}

/// One old name and the new one it becomes.
struct Rule {
    scope: Scope,
    shape: Shape,
    from: &'static str,
    to: &'static str,
}

const fn rule(scope: Scope, shape: Shape, from: &'static str, to: &'static str) -> Rule {
    Rule { scope, shape, from, to }
}

/// The renames, first match wins. A token a prefix rule matches with
/// nothing after the prefix (`cpe-no-`) is not rewritten and is a leftover.
const RULES: &[Rule] = &[
    rule(Scope::CustomProperty, Shape::Prefix, "--driven-", DRIVEN_VAR_PREFIX),
    rule(Scope::CustomProperty, Shape::Prefix, "--tei-", THEME_VAR_PREFIX),
    rule(Scope::Any, Shape::Prefix, "cpe-x-", FOREIGN_PREFIX),
    rule(Scope::Any, Shape::Prefix, "cpe-no-", NO_PREFIX),
    rule(Scope::Any, Shape::Prefix, "cpe-behaviour-", BEHAVIOUR_PREFIX),
    rule(Scope::Any, Shape::Prefix, "cpe-level-", LEVEL_PREFIX),
    rule(Scope::Any, Shape::Exact, "cpe-injected", LABEL_CLASS),
    rule(Scope::Any, Shape::Exact, "cpc-entity-link", LINK_ENTITY_CLASS),
    rule(Scope::Any, Shape::Prefix, "cpc-", DATEI_PREFIX),
    rule(Scope::Any, Shape::Prefix, "cpe-", TEI_PREFIX),
    rule(Scope::Class, Shape::Exact, "grid-main", GRID_CLASS),
    rule(Scope::Class, Shape::Exact, "grid-main-cell", GRID_CELL_CLASS),
    rule(Scope::Class, Shape::Prefix, "grid-main-cell-", GRID_CELL_PREFIX),
    rule(Scope::Class, Shape::Prefix, "grid-slot-", SLOT_CLASS_PREFIX),
    rule(Scope::Class, Shape::Exact, "driven", DRIVEN_CLASS),
    rule(Scope::Class, Shape::Prefix, "driven-", DRIVEN_PREFIX),
    rule(Scope::Class, Shape::Exact, "dt", TABLE_CLASS),
    rule(Scope::Class, Shape::Prefix, "dt-", TABLE_PREFIX),
    rule(Scope::Class, Shape::Exact, "hi-match", HIGHLIGHT_CLASS),
    rule(Scope::Class, Shape::Exact, "search-hit", SEARCH_HIT_CLASS),
    rule(
        Scope::Class,
        Shape::Exact,
        "search-hit-approximate",
        SEARCH_HIT_APPROXIMATE_CLASS,
    ),
];

/// How much of [`RULES`] a text gets.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rewrite {
    All,
    /// Custom-property rules only.
    CustomProperties,
}

/// The first rule matching `token`, and what follows its `from`.
fn matching_rule<'a>(token: &'a Token<'_>, only: Rewrite) -> Option<(&'static Rule, &'a str)> {
    RULES.iter().find_map(|r| {
        let in_scope = match r.scope {
            Scope::CustomProperty => token.kind == TokenKind::CustomProperty,
            Scope::Class => token.kind == TokenKind::Class && only == Rewrite::All,
            Scope::Any => only == Rewrite::All,
        };
        if !in_scope {
            return None;
        }
        match r.shape {
            Shape::Exact => (token.text == r.from).then_some((r, "")),
            Shape::Prefix => token.text.strip_prefix(r.from).map(|rest| (r, rest)),
        }
    })
}

/// The new name of `token`, or `None` when no rule applies.
fn new_name(token: &Token<'_>, only: Rewrite) -> Option<String> {
    let (r, rest) = matching_rule(token, only)?;
    match r.shape {
        Shape::Exact => Some(r.to.to_string()),
        Shape::Prefix if rest.is_empty() => None,
        Shape::Prefix => Some(format!("{}{rest}", r.to)),
    }
}

/// Whether `token` still looks like an old name: a rule matches it, or it
/// is any `cpe-`/`cpc-` name in any case.
fn is_leftover(token: &Token<'_>) -> bool {
    let lower = token.text.trim_start_matches("--").to_ascii_lowercase();
    matching_rule(token, Rewrite::All).is_some() || lower.starts_with("cpe-") || lower.starts_with("cpc-")
}

/// Rewrite every old token of a CSS text; returns the text and the number
/// of tokens changed.
fn rewrite_css(text: &str, only: Rewrite) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    let mut count = 0;
    for token in css_tokens(text) {
        if let Some(new) = new_name(&token, only) {
            out.push_str(&text[at..token.start]);
            out.push_str(&new);
            at = token.end;
            count += 1;
        }
    }
    out.push_str(&text[at..]);
    (out, count)
}

fn scan_css(location: &str, text: &str, out: &mut Vec<Leftover>) {
    for token in css_tokens(text).iter().filter(|t| is_leftover(t)) {
        out.push(Leftover {
            location: location.to_string(),
            token: token.text.to_string(),
        });
    }
}

// ===== Writing strings back ============================================

/// Replace the string `value`, keeping its decor and, where the new
/// text allows it, its single-line literal (`'…'`) quoting.
fn set_string(value: &mut Value, new: &str) {
    let Value::String(old) = &*value else {
        return;
    };
    let was_literal = old
        .as_repr()
        .and_then(|r| r.as_raw().as_str())
        .is_some_and(|raw| raw.starts_with('\'') && !raw.starts_with("\'\'\'"));
    let literal_ok = !new.contains('\'') && !new.chars().any(char::is_control);
    let decor = old.decor().clone();
    let mut new_value = if was_literal && literal_ok {
        format!("'{new}'")
            .parse::<Value>()
            .expect("a single-line literal without quotes or control characters parses")
    } else {
        Value::from(new)
    };
    *new_value.decor_mut() = decor;
    *value = new_value;
}

fn set_integer(item: &mut Item, n: i64) {
    let decor = item.as_value().map(|v| v.decor().clone());
    let mut value = Value::from(n);
    if let Some(d) = decor {
        *value.decor_mut() = d;
    }
    *item = Item::Value(value);
}

// ===== Walking the document ============================================

fn tables_mut(item: &mut Item) -> Vec<&mut dyn TableLike> {
    match item {
        Item::ArrayOfTables(a) => a.iter_mut().map(|t| t as &mut dyn TableLike).collect(),
        Item::Value(Value::Array(a)) => a
            .iter_mut()
            .filter_map(|v| v.as_inline_table_mut().map(|t| t as &mut dyn TableLike))
            .collect(),
        _ => Vec::new(),
    }
}

fn str_of(table: &dyn TableLike, key: &str) -> Option<String> {
    table.get(key).and_then(Item::as_str).map(str::to_string)
}

fn json_error(view: &str, key: &str, e: impl std::fmt::Display) -> IrError {
    IrError::ConfigConvertJson {
        view: view.to_string(),
        key: key.to_string(),
        message: e.to_string(),
    }
}

/// The selector strings of a JSON entry: for `whitespace.rules` each
/// rule's `after` and the `selector` of each `unless_next` condition, for
/// `links.references` each row's `selector`. Every other field is left
/// alone.
fn json_selectors_mut(is_rules: bool, json: &mut Json) -> Vec<&mut String> {
    let mut out = Vec::new();
    for entry in json.as_array_mut().into_iter().flatten() {
        for (key, value) in entry.as_object_mut().into_iter().flatten() {
            match (is_rules, key.as_str(), value) {
                (true, "after", Json::String(s)) | (false, "selector", Json::String(s)) => out.push(s),
                (true, "unless_next", Json::Array(conditions)) => {
                    for condition in conditions {
                        if let Some(Json::String(s)) = condition.get_mut("selector") {
                            out.push(s);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn parse_json_array(view: &str, key: &str, json: &str) -> Result<Json, IrError> {
    let value: Json = serde_json::from_str(json).map_err(|e| json_error(view, key, e))?;
    if value.is_array() {
        Ok(value)
    } else {
        Err(json_error(view, key, "expected a JSON array"))
    }
}

fn rewrite_json(view: &str, key: &str, json: &str) -> Result<(String, usize), IrError> {
    let mut value = parse_json_array(view, key, json)?;
    let mut count = 0;
    for sel in json_selectors_mut(key == ViewConfigKey::WhitespaceRules.to_dotted(), &mut value) {
        let (new, n) = rewrite_css(sel, Rewrite::All);
        *sel = new;
        count += n;
    }
    let text = if count == 0 {
        json.to_string()
    } else {
        serde_json::to_string(&value).map_err(|e| json_error(view, key, e))?
    };
    Ok((text, count))
}

/// Drop `mode` from `project.whitespace_config` and give it
/// `honour_xml_space = true` when it has no switch.
fn replace_whitespace_mode(doc: &mut DocumentMut) {
    let Some(ws) = doc
        .get_mut("project")
        .and_then(|p| p.get_mut("whitespace_config"))
        .and_then(Item::as_table_like_mut)
    else {
        return;
    };
    ws.remove("mode");
    if ws.get("honour_xml_space").is_none() {
        ws.insert("honour_xml_space", Item::Value(Value::from(true)));
    }
}

/// Wrap the `unless_next` object of every whitespace rule, in every view,
/// into a list of one condition.
fn wrap_unless_next(doc: &mut DocumentMut) -> Result<(), IrError> {
    let rules_key = ViewConfigKey::WhitespaceRules.to_dotted();
    let Some(views) = doc.get_mut("views") else {
        return Ok(());
    };
    for (i, view) in tables_mut(views).into_iter().enumerate() {
        let name = str_of(view, "name").unwrap_or_else(|| format!("views[{i}]"));
        let Some(config) = view.get_mut("config") else {
            continue;
        };
        for entry in tables_mut(config) {
            if str_of(entry, "key").as_deref() != Some(rules_key.as_str()) {
                continue;
            }
            let Some(item) = entry.get_mut("value") else {
                continue;
            };
            let Some(value) = item.as_str().map(str::to_string) else {
                continue;
            };
            let mut json = parse_json_array(&name, &rules_key, &value)?;
            let mut wrapped = false;
            for rule in json.as_array_mut().into_iter().flatten() {
                let Some(next) = rule.get_mut("unless_next") else {
                    continue;
                };
                if next.is_object() {
                    *next = Json::Array(vec![next.take()]);
                    wrapped = true;
                }
            }
            if wrapped {
                let new = serde_json::to_string(&json).map_err(|e| json_error(&name, &rules_key, e))?;
                if let Some(value) = item.as_value_mut() {
                    set_string(value, &new);
                }
            }
        }
    }
    Ok(())
}

// ===== Text from an attribute ==========================================

/// The legacy per-view key the converter lifts into realisations.
const TEXT_FROM_ATTRIBUTE_KEY: &str = "text.from_attribute";

fn realisation_name_for(element: &str, attribute: &str, taken: &[String]) -> String {
    unique_name(&format!("{element}-{attribute}"), taken)
}

/// `base` as a realisation name, with `-2`, `-3`, ... when `taken` holds it.
fn unique_name(base: &str, taken: &[String]) -> String {
    let base: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let mut name = base.clone();
    let mut n = 2;
    while taken.contains(&name) {
        name = format!("{base}-{n}");
        n += 1;
    }
    name
}

/// What a view's `config` held under a key.
enum Taken {
    /// No entry.
    Missing,
    /// An entry whose value is a string; the entry is removed.
    Text(String),
    /// An entry whose value is not a string; the entry stays.
    NotText,
}

/// Remove the config entry `key` of a view's `config` and return its value.
fn take_config_entry(config: &mut Item, key: &str) -> Taken {
    let Some(index) = tables_mut(config)
        .iter()
        .position(|entry| str_of(&**entry, "key").as_deref() == Some(key))
    else {
        return Taken::Missing;
    };
    let value = tables_mut(config)[index]
        .get("value")
        .and_then(Item::as_str)
        .map(str::to_string);
    let Some(value) = value else {
        return Taken::NotText;
    };
    match config {
        Item::ArrayOfTables(a) => a.remove(index),
        Item::Value(Value::Array(a)) => {
            a.remove(index);
        }
        _ => {}
    }
    Taken::Text(value)
}

/// Set the config entry `key` to `value`, replacing the entry or adding one.
fn put_config_entry(view: &mut dyn TableLike, key: &str, value: &str) {
    if view.get("config").is_none() {
        view.insert("config", Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
    }
    let config = view.get_mut("config").expect("config was just ensured");
    for entry in tables_mut(config) {
        if str_of(entry, "key").as_deref() == Some(key) {
            entry.insert("value", toml_edit::value(value));
            return;
        }
    }
    match config {
        Item::ArrayOfTables(a) => {
            let mut table = toml_edit::Table::new();
            table.insert("key", toml_edit::value(key));
            table.insert("value", toml_edit::value(value));
            a.push(table);
        }
        Item::Value(Value::Array(a)) => {
            let mut table = toml_edit::InlineTable::new();
            table.insert("key", Value::from(key));
            table.insert("value", Value::from(value));
            a.push(table);
        }
        _ => {}
    }
}

/// Names of the realisations the project already declares.
fn declared_realisation_names(doc: &DocumentMut) -> Vec<String> {
    let Some(list) = doc.get("project").and_then(|p| p.get("realisation")) else {
        return Vec::new();
    };
    match list {
        Item::ArrayOfTables(a) => a.iter().filter_map(|t| str_of(t, "name")).collect(),
        Item::Value(Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_inline_table().and_then(|t| str_of(t, "name")))
            .collect(),
        _ => Vec::new(),
    }
}

fn declare_value_realisation(doc: &mut DocumentMut, name: &str, element: &str, attribute: &str) {
    let mut place = toml_edit::InlineTable::new();
    place.insert("element", Value::from(element));
    place.insert("attribute", Value::from(attribute));
    declare_realisation(doc, name, place);
}

fn declare_realisation(doc: &mut DocumentMut, name: &str, place: toml_edit::InlineTable) {
    let mut places = toml_edit::Array::new();
    places.push(place);
    let mut table = toml_edit::Table::new();
    table.insert("name", toml_edit::value(name));
    table.insert("places", toml_edit::value(places));

    if doc.get("project").is_none() {
        doc.insert("project", Item::Table(toml_edit::Table::new()));
    }
    let Some(project) = doc.get_mut("project").and_then(Item::as_table_like_mut) else {
        return;
    };
    if project.get("realisation").is_none() {
        project.insert("realisation", Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
    }
    match project.get_mut("realisation") {
        Some(Item::ArrayOfTables(a)) => a.push(table),
        Some(Item::Value(Value::Array(a))) => {
            let mut inline = table.into_inline_table();
            inline.fmt();
            a.push(inline);
        }
        _ => {}
    }
}

/// Lift each view's `text.from_attribute` rules into realisations and
/// `view.realisation` settings; returns the realisations made and the rules it left: those whose
/// element or attribute is not a usable name.
fn lift_text_from_attribute(doc: &mut DocumentMut) -> Result<(Vec<CreatedRealisation>, Vec<Leftover>), IrError> {
    let mut taken = declared_realisation_names(doc);
    let mut created: Vec<CreatedRealisation> = Vec::new();
    let mut leftovers = Vec::new();

    if let Some(views) = doc.get_mut("views") {
        for (i, view) in tables_mut(views).into_iter().enumerate() {
            let name = str_of(view, "name").unwrap_or_else(|| format!("views[{i}]"));
            let location = format!("views[{name}].config[{TEXT_FROM_ATTRIBUTE_KEY}]");
            let rules = match view
                .get_mut("config")
                .map(|config| take_config_entry(config, TEXT_FROM_ATTRIBUTE_KEY))
            {
                None | Some(Taken::Missing) => continue,
                Some(Taken::NotText) => return Err(json_error(&name, TEXT_FROM_ATTRIBUTE_KEY, "expected a string")),
                Some(Taken::Text(json)) => parse_json_array(&name, TEXT_FROM_ATTRIBUTE_KEY, &json)?,
            };
            let mut settings = serde_json::Map::new();
            for rule in rules.as_array().into_iter().flatten() {
                let field = |f: &str| {
                    rule.get(f)
                        .and_then(Json::as_str)
                        .map(str::to_string)
                        .ok_or_else(|| json_error(&name, TEXT_FROM_ATTRIBUTE_KEY, format!("a rule needs a string {f}")))
                };
                let (element, attribute) = (field("element")?, field("attribute")?);
                if !is_usable_name(&element) || !is_usable_name(&attribute) {
                    leftovers.push(Leftover { location: location.clone(), token: rule.to_string() });
                    continue;
                }
                let realisation = realisation_for(&mut created, &mut taken, Some(&name), &element, &attribute);
                settings.insert(realisation, serde_json::json!({ "level": attribute, "substitute": true }));
            }
            merge_view_realisation(view, &name, settings)?;
        }
    }
    for c in &created {
        declare_value_realisation(doc, &c.name, &c.element, &c.attribute);
    }
    Ok((created, leftovers))
}

/// Whether `name` can be the element or attribute of a realisation's value place: an XML name
/// that is not a reserved word.
fn is_usable_name(name: &str) -> bool {
    XmlName::try_from(name.to_string()).is_ok() && ![ALL, TEXT_LEVEL, NONE_LEVEL].contains(&name)
}

/// The realisation holding the value place `element`/`attribute`, made when no view had the pair
/// yet; `view` is recorded as substituting it.
fn realisation_for(
    created: &mut Vec<CreatedRealisation>,
    taken: &mut Vec<String>,
    view: Option<&str>,
    element: &str,
    attribute: &str,
) -> String {
    if let Some(c) = created.iter_mut().find(|c| c.element == element && c.attribute == attribute) {
        if let Some(view) = view.filter(|view| !c.views.iter().any(|v| v == view)) {
            c.views.push(view.to_string());
        }
        return c.name.clone();
    }
    let name = realisation_name_for(element, attribute, taken);
    taken.push(name.clone());
    created.push(CreatedRealisation {
        name: name.clone(),
        element: element.to_string(),
        attribute: attribute.to_string(),
        views: view.map(str::to_string).into_iter().collect(),
    });
    name
}

/// Merge `settings` into the view's `view.realisation` entry, over what the view already has.
fn merge_view_realisation(
    view: &mut dyn TableLike,
    name: &str,
    settings: serde_json::Map<String, Json>,
) -> Result<(), IrError> {
    let key = ViewConfigKey::ViewRealisation.to_dotted();
    let existing = match view.get_mut("config").map(|config| take_config_entry(config, &key)) {
        None | Some(Taken::Missing) => None,
        Some(Taken::Text(text)) => Some(text),
        Some(Taken::NotText) => return Err(json_error(name, &key, "expected a string")),
    };
    let mut merged = match existing {
        Some(text) => match serde_json::from_str::<Json>(&text).map_err(|e| json_error(name, &key, e))? {
            Json::Object(map) => map,
            _ => return Err(json_error(name, &key, "expected a JSON object")),
        },
        None => serde_json::Map::new(),
    };
    merged.extend(settings);
    let text = serde_json::to_string(&Json::Object(merged)).map_err(|e| json_error(name, &key, e))?;
    put_config_entry(view, &key, &text);
    Ok(())
}

// ===== Search profile ==================================================

/// What a profile rule held that the converter lifts.
struct RuleInfo {
    element: String,
    kind: Option<String>,
    normalized_from: Option<String>,
    /// The elements the rule's child roles name as readings.
    readings: Vec<String>,
    predicate: bool,
}

/// A place the converter is to declare.
enum Lifted {
    Pair { element: String, forms: Vec<String> },
    Optional { element: String },
}

fn tables_ref(item: &Item) -> Vec<&dyn TableLike> {
    match item {
        Item::ArrayOfTables(a) => a.iter().map(|t| t as &dyn TableLike).collect(),
        Item::Value(Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_inline_table().map(|t| t as &dyn TableLike))
            .collect(),
        _ => Vec::new(),
    }
}

fn rule_info(rule: &dyn TableLike) -> RuleInfo {
    RuleInfo {
        element: str_of(rule, "element").unwrap_or_default(),
        kind: str_of(rule, "kind"),
        normalized_from: str_of(rule, "normalized_from"),
        readings: rule
            .get("children")
            .map(tables_ref)
            .unwrap_or_default()
            .into_iter()
            .filter(|c| str_of(*c, "role").as_deref() == Some("reading"))
            .filter_map(|c| str_of(c, "element"))
            .collect(),
        predicate: rule.get("attr").is_some() || rule.get("ancestor").is_some(),
    }
}

/// The TEI default declaration's single-place realisations: name, element
/// and forms (empty for an optional place).
fn tei_places() -> Vec<(String, String, Vec<String>)> {
    datei_core::processing::realisation::tei_default_declaration()
        .iter()
        .filter_map(|r| {
            let place = r.places().first()?;
            let forms = match place.kind() {
                PlaceKind::Pair { forms } => forms.iter().map(|f| f.as_str().to_string()).collect(),
                _ => Vec::new(),
            };
            Some((r.name().as_str().to_string(), place.element().as_str().to_string(), forms))
        })
        .collect()
}

fn same_forms(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|f| b.contains(f))
}

/// Remove from the profile the keys and kinds the format dropped, lifting
/// them into realisations; returns the places made (value places are added to
/// `created`) and what could not be lifted.
fn lift_search_profile(
    doc: &mut DocumentMut,
    created: &mut Vec<CreatedRealisation>,
) -> (Vec<CreatedPlace>, Vec<Leftover>) {
    let mut places: Vec<CreatedPlace> = Vec::new();
    let mut leftovers = Vec::new();
    let mut taken = declared_realisation_names(doc);
    let mut lifted: Vec<Lifted> = Vec::new();
    let mut values: Vec<(String, String)> = Vec::new();
    let tei = tei_places();
    let note = |element: &str, what: &str| Leftover {
        location: format!("project.search_profile.rule[{element}]"),
        token: what.to_string(),
    };

    let Some(rules) = doc
        .get_mut("project")
        .and_then(Item::as_table_like_mut)
        .and_then(|p| p.get_mut("search_profile"))
        .and_then(Item::as_table_like_mut)
        .and_then(|s| s.get_mut("rule"))
    else {
        return (places, leftovers);
    };
    let infos: Vec<RuleInfo> = tables_ref(rules).into_iter().map(rule_info).collect();

    for info in &infos {
        let element = info.element.as_str();
        if let Some(attribute) = &info.normalized_from {
            if is_usable_name(element) && is_usable_name(attribute) {
                values.push((element.to_string(), attribute.clone()));
            } else {
                leftovers.push(note(element, &format!("normalized_from = {attribute:?}")));
            }
        }
        match info.kind.as_deref() {
            Some("variants") => {
                let forms: Vec<Vec<String>> = if info.readings.len() >= 2 {
                    vec![info.readings.clone()]
                } else {
                    tei.iter()
                        .filter(|(_, e, forms)| e == element && !forms.is_empty())
                        .map(|(_, _, forms)| forms.clone())
                        .collect()
                };
                if forms.is_empty() || !is_usable_name(element) || forms.iter().flatten().any(|f| !is_usable_name(f)) {
                    leftovers.push(note(element, "kind = \"variants\""));
                }
                for forms in forms {
                    if is_usable_name(element) && forms.iter().all(|f| is_usable_name(f)) {
                        lifted.push(Lifted::Pair { element: element.to_string(), forms });
                    }
                }
            }
            Some("optional") if is_usable_name(element) => {
                lifted.push(Lifted::Optional { element: element.to_string() })
            }
            Some("optional") => leftovers.push(note(element, "kind = \"optional\"")),
            _ => {}
        }
        if info.predicate
            && (info.normalized_from.is_some() || matches!(info.kind.as_deref(), Some("variants" | "optional")))
        {
            leftovers.push(note(
                element,
                "attr or ancestor predicate; the place applies wherever the element occurs",
            ));
        }
    }

    // Edit the rules: drop the lifted keys and kinds.
    let mut drop: Vec<usize> = Vec::new();
    for (i, rule) in tables_mut(rules).into_iter().enumerate() {
        let info = &infos[i];
        let lifted_kind = matches!(info.kind.as_deref(), Some("variants" | "optional"));
        if info.normalized_from.is_none() && !lifted_kind {
            continue;
        }
        rule.remove("normalized_from");
        if lifted_kind {
            rule.remove("kind");
        }
        if let Some(children) = rule.get_mut("children") {
            match children {
                Item::ArrayOfTables(a) => {
                    let readings: Vec<usize> = a
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| str_of(*c, "role").as_deref() == Some("reading"))
                        .map(|(i, _)| i)
                        .collect();
                    for at in readings.into_iter().rev() {
                        a.remove(at);
                    }
                    if a.is_empty() {
                        rule.remove("children");
                    }
                }
                Item::Value(Value::Array(a)) => {
                    let readings: Vec<usize> = a
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| {
                            c.as_inline_table().and_then(|t| str_of(t, "role")).as_deref() == Some("reading")
                        })
                        .map(|(i, _)| i)
                        .collect();
                    for at in readings.into_iter().rev() {
                        a.remove(at);
                    }
                    if a.is_empty() {
                        rule.remove("children");
                    }
                }
                _ => {}
            }
        }
        let alone = infos.iter().filter(|o| o.element == info.element).count() == 1;
        let bare = rule.iter().all(|(k, _)| matches!(k, "element" | "kind" | "attr" | "ancestor"));
        if lifted_kind && bare && alone {
            drop.push(i);
        } else if lifted_kind && !alone {
            // Another rule of the element could apply in its place.
            rule.insert("kind", toml_edit::value("join"));
        }
    }
    for at in drop.into_iter().rev() {
        match rules {
            Item::ArrayOfTables(a) => a.remove(at),
            Item::Value(Value::Array(a)) => {
                a.remove(at);
            }
            _ => {}
        }
    }

    for (element, attribute) in values {
        if !created.iter().any(|c| c.element == element && c.attribute == attribute) {
            let name = realisation_for(created, &mut taken, None, &element, &attribute);
            declare_value_realisation(doc, &name, &element, &attribute);
        }
    }
    for place in lifted {
        let (element, forms) = match place {
            Lifted::Pair { element, forms } => (element, forms),
            Lifted::Optional { element } => (element, Vec::new()),
        };
        if places.iter().any(|p| p.element == element && same_forms(&p.forms, &forms)) {
            continue;
        }
        declare_place(doc, &mut taken, &tei, &element, forms, &mut places);
    }
    (places, leftovers)
}

/// Declare the place `element` with `forms` (none for an optional place) in
/// a realisation of its own, and record it in `places`.
fn declare_place(
    doc: &mut DocumentMut,
    taken: &mut Vec<String>,
    tei: &[(String, String, Vec<String>)],
    element: &str,
    forms: Vec<String>,
    places: &mut Vec<CreatedPlace>,
) {
    let base = match tei.iter().find(|(_, e, f)| e == element && same_forms(f, &forms)) {
        Some((name, ..)) => name.clone(),
        None if forms.is_empty() => format!("{element}-optional"),
        None => format!("{element}-{}", forms.join("-")),
    };
    let name = unique_name(&base, taken);
    taken.push(name.clone());
    let mut place = toml_edit::InlineTable::new();
    place.insert("element", Value::from(element));
    if forms.is_empty() {
        place.insert("optional", Value::from(true));
    } else {
        place.insert("forms", Value::Array(forms.iter().map(|f| Value::from(f.as_str())).collect()));
    }
    declare_realisation(doc, &name, place);
    places.push(CreatedPlace { name, element: element.to_string(), forms });
}

/// The TEI default declaration's realisations, for a project whose
/// realisations come from conversion alone; they would otherwise be replaced
/// by the realisations the conversion made.
fn declare_tei_default(doc: &mut DocumentMut, places: &mut Vec<CreatedPlace>) {
    let mut taken = declared_realisation_names(doc);
    let tei = tei_places();
    for (_, element, forms) in tei.iter() {
        declare_place(doc, &mut taken, &tei, element, forms.clone(), places);
    }
}

/// Rewrite the texts of every view; returns the number of tokens changed.
fn rewrite_views(doc: &mut DocumentMut) -> Result<usize, IrError> {
    let rules_key = ViewConfigKey::WhitespaceRules.to_dotted();
    let refs_key = ViewConfigKey::LinksReferences.to_dotted();
    let css_key = ViewConfigKey::ViewColumnControlCss.to_dotted();
    let mut total = 0;
    let Some(views) = doc.get_mut("views") else {
        return Ok(0);
    };
    for (i, view) in tables_mut(views).into_iter().enumerate() {
        let name = str_of(view, "name").unwrap_or_else(|| format!("views[{i}]"));
        if let Some(styles) = view.get_mut("edited_styles") {
            for style in tables_mut(styles) {
                for (field, only) in [("selector", Rewrite::All), ("css_body", Rewrite::CustomProperties)] {
                    if let Some(item) = style.get_mut(field) {
                        if let Some(text) = item.as_str() {
                            let (new, n) = rewrite_css(text, only);
                            if n > 0 {
                                if let Some(value) = item.as_value_mut() {
                                    set_string(value, &new);
                                }
                                total += n;
                            }
                        }
                    }
                }
            }
        }
        if let Some(config) = view.get_mut("config") {
            for entry in tables_mut(config) {
                let Some(key) = str_of(entry, "key") else {
                    continue;
                };
                if key != rules_key && key != refs_key && key != css_key {
                    continue;
                }
                let Some(item) = entry.get_mut("value") else {
                    continue;
                };
                let Some(value) = item.as_str().map(str::to_string) else {
                    continue;
                };
                let (new, n) = if key == css_key {
                    rewrite_css(&value, Rewrite::All)
                } else {
                    rewrite_json(&name, &key, &value)?
                };
                if n > 0 {
                    if let Some(value) = item.as_value_mut() {
                        set_string(value, &new);
                    }
                    total += n;
                }
            }
        }
    }
    Ok(total)
}

/// Refuse a table name the table name rule rejects, e.g. one reserved
/// for the classes of a table's own markup.
fn check_table_names(doc: &mut DocumentMut) -> Result<(), IrError> {
    let Some(views) = doc.get_mut("views") else {
        return Ok(());
    };
    for (i, view) in tables_mut(views).into_iter().enumerate() {
        let name = str_of(view, "name").unwrap_or_else(|| format!("views[{i}]"));
        let Some(tables) = view.get_mut("tables") else {
            continue;
        };
        for table in tables_mut(tables) {
            let Some(table_name) = str_of(table, "name") else {
                continue;
            };
            if let Some(message) = name_error("table", &table_name) {
                return Err(IrError::ConfigConvertTableName { view: name, table: table_name, message });
            }
        }
    }
    Ok(())
}

fn label_of(table: &dyn TableLike, index: usize) -> String {
    str_of(table, "key")
        .or_else(|| str_of(table, "name"))
        .unwrap_or_else(|| index.to_string())
}

/// Receives every string of a document with its location, and the config
/// key when the string is the JSON value of a `whitespace.rules` or
/// `links.references` entry.
type Sink<'a> = dyn FnMut(&str, &str, Option<&str>) + 'a;

fn walk_item(location: &str, item: &Item, json_key: Option<&str>, sink: &mut Sink<'_>) {
    match item {
        Item::Value(v) => walk_value(location, v, json_key, sink),
        Item::Table(t) => walk_table(location, t, sink),
        Item::ArrayOfTables(a) => {
            for (i, t) in a.iter().enumerate() {
                walk_table(&format!("{location}[{}]", label_of(t, i)), t, sink);
            }
        }
        Item::None => {}
    }
}

fn walk_value(location: &str, value: &Value, json_key: Option<&str>, sink: &mut Sink<'_>) {
    match value {
        Value::String(s) => sink(location, s.value(), json_key),
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                match v {
                    Value::InlineTable(t) => walk_table(&format!("{location}[{}]", label_of(t, i)), t, sink),
                    other => walk_value(&format!("{location}[{i}]"), other, None, sink),
                }
            }
        }
        Value::InlineTable(t) => walk_table(location, t, sink),
        _ => {}
    }
}

fn walk_table(location: &str, table: &dyn TableLike, sink: &mut Sink<'_>) {
    let json_key = str_of(table, "key").filter(|k| {
        k == &ViewConfigKey::WhitespaceRules.to_dotted() || k == &ViewConfigKey::LinksReferences.to_dotted()
    });
    for (key, item) in table.iter() {
        let here = if location.is_empty() {
            key.to_string()
        } else {
            format!("{location}.{key}")
        };
        let json_key = json_key.as_deref().filter(|_| key == "value");
        walk_item(&here, item, json_key, sink);
    }
}

/// Every string outside `meta`, handed to `sink`.
fn walk_document(doc: &DocumentMut, sink: &mut Sink<'_>) {
    for (key, item) in doc.iter() {
        if key != "meta" {
            walk_item(key, item, None, sink);
        }
    }
}

fn scan_json_selectors(location: &str, key: &str, json: &str, out: &mut Vec<Leftover>) {
    if let Ok(mut value) = parse_json_array("", key, json) {
        let is_rules = key == ViewConfigKey::WhitespaceRules.to_dotted();
        for sel in json_selectors_mut(is_rules, &mut value) {
            scan_css(location, sel, out);
        }
    }
}

// ===== Paths ===========================================================

/// Hand every path field of the document to `f`, with its location.
fn visit_paths(doc: &mut DocumentMut, f: &mut dyn FnMut(&str, &mut Value)) {
    if let Some(views) = doc.get_mut("views") {
        for (i, view) in tables_mut(views).into_iter().enumerate() {
            let name = str_of(view, "name").unwrap_or_else(|| i.to_string());
            for list in ["files", "split", "chunks"] {
                let Some(entries) = view.get_mut(list) else {
                    continue;
                };
                for (j, entry) in tables_mut(entries).into_iter().enumerate() {
                    if let Some(v) = entry.get_mut("original_path").and_then(Item::as_value_mut) {
                        f(&format!("views[{name}].{list}[{j}].original_path"), v);
                    }
                }
            }
            let Some(tables) = view.get_mut("tables") else {
                continue;
            };
            for (j, table) in tables_mut(tables).into_iter().enumerate() {
                let label = label_of(table, j);
                let paths = table
                    .get_mut("files")
                    .and_then(Item::as_table_like_mut)
                    .and_then(|files| files.get_mut("paths"))
                    .and_then(Item::as_array_mut);
                for (k, v) in paths.into_iter().flat_map(|a| a.iter_mut().enumerate()) {
                    f(&format!("views[{name}].tables[{label}].files.paths[{k}]"), v);
                }
            }
        }
    }
    let Some(project) = doc.get_mut("project") else {
        return;
    };
    let Some(entries) = project.get_mut("registers") else {
        return;
    };
    for (j, entry) in tables_mut(entries).into_iter().enumerate() {
        let label = str_of(entry, "id").unwrap_or_else(|| j.to_string());
        if let Some(v) = entry.get_mut("file").and_then(Item::as_value_mut) {
            f(&format!("project.registers[{label}].file"), v);
        }
    }
}

// ===== Index-page keys =================================================

/// Drop `project.indexes`, the header entries naming an index, and the
/// `occurrences.index` view entries.
fn drop_index_page_keys(doc: &mut DocumentMut) {
    if let Some(project) = doc.get_mut("project").and_then(Item::as_table_like_mut) {
        project.remove("indexes");
        if let Some(header) = project.get_mut("header") {
            retain_tables(header, |t| t.get("index").is_none());
        }
    }
    if let Some(views) = doc.get_mut("views") {
        for view in tables_mut(views) {
            if let Some(config) = view.get_mut("config") {
                retain_tables(config, |t| str_of(t, "key").as_deref() != Some("occurrences.index"));
            }
        }
    }
}

/// Keep the tables of the list `item` that `keep` accepts.
fn retain_tables(item: &mut Item, keep: impl Fn(&dyn TableLike) -> bool) {
    match item {
        Item::ArrayOfTables(a) => a.retain(|t| keep(t)),
        Item::Value(Value::Array(a)) => a.retain(|v| v.as_inline_table().is_none_or(|t| keep(t))),
        _ => {}
    }
}

/// Whether `needle` (`{segment}/`) occurs in `text` where a path starts:
/// at the beginning, or after a character that cannot be part of a
/// segment name (`[A-Za-z0-9._-]`).
fn starts_a_path(text: &str, needle: &str) -> bool {
    text.match_indices(needle).any(|(i, _)| {
        text[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
    })
}

fn distinct(paths: impl IntoIterator<Item = String>) -> Vec<String> {
    let set: std::collections::BTreeSet<String> = paths.into_iter().collect();
    set.into_iter().collect()
}

/// The directory name to drop from every path: the one given (`""` drops
/// nothing), or else the first segment all paths share when every path
/// has a non-empty first segment and a non-empty rest after it.
fn segment_to_strip(paths: &[String], given: Option<&str>) -> Result<Option<String>, IrError> {
    if let Some(given) = given {
        let segment = given.strip_suffix('/').unwrap_or(given);
        if segment.is_empty() {
            return Ok(None);
        }
        let prefix = format!("{segment}/");
        let lacking = distinct(
            paths
                .iter()
                .filter(|p| p.strip_prefix(&prefix).is_none_or(str::is_empty))
                .cloned(),
        );
        if !lacking.is_empty() {
            return Err(IrError::ConfigConvertPrefixMissing { prefix: segment.to_string(), paths: lacking });
        }
        return Ok(Some(segment.to_string()));
    }
    let firsts: std::collections::BTreeSet<Option<&str>> = paths
        .iter()
        .map(|p| {
            p.split_once('/')
                .filter(|(first, rest)| !first.is_empty() && !rest.is_empty())
                .map(|(first, _)| first)
        })
        .collect();
    match firsts.into_iter().collect::<Vec<_>>().as_slice() {
        [] | [None] => Ok(None),
        [Some(first)] => Ok(Some((*first).to_string())),
        _ => Err(IrError::ConfigConvertMixedPaths { paths: distinct(paths.iter().cloned()) }),
    }
}

/// Give every chunk's `durable_id` the file token of its `original_path`,
/// keeping the body after the first `~`.
fn retoken_chunks(doc: &mut DocumentMut) -> Result<(), IrError> {
    let Some(views) = doc.get_mut("views") else {
        return Ok(());
    };
    for (i, view) in tables_mut(views).into_iter().enumerate() {
        let name = str_of(view, "name").unwrap_or_else(|| format!("views[{i}]"));
        let Some(chunks) = view.get_mut("chunks") else {
            continue;
        };
        for chunk in tables_mut(chunks) {
            let (Some(path), Some(id)) = (str_of(chunk, "original_path"), str_of(chunk, "durable_id")) else {
                continue;
            };
            let Some((_, body)) = id.split_once('~') else {
                return Err(IrError::ConfigConvertChunkId { view: name, chunk: id });
            };
            // The body is kept as written; `XmlId` renders it verbatim.
            let new = durable_id::build(&durable_id::file_token(&path), IdBody::XmlId(body));
            if new != id {
                if let Some(v) = chunk.get_mut("durable_id").and_then(Item::as_value_mut) {
                    set_string(v, &new);
                }
            }
        }
    }
    Ok(())
}

/// Make every path logical; returns the directory name dropped and how
/// many paths lost it. A path that is not a logical path afterwards is
/// refused, naming its location.
fn rewrite_paths(doc: &mut DocumentMut, strip_prefix: Option<&str>) -> Result<(Option<String>, usize), IrError> {
    let mut paths = Vec::new();
    visit_paths(doc, &mut |_, v| {
        if let Some(s) = v.as_str() {
            paths.push(s.to_string());
        }
    });
    let stripped = segment_to_strip(&paths, strip_prefix)?;
    let mut count = 0;
    if let Some(segment) = &stripped {
        let prefix = format!("{segment}/");
        visit_paths(doc, &mut |_, v| {
            if let Some(rest) = v.as_str().and_then(|s| s.strip_prefix(&prefix)) {
                let rest = rest.to_string();
                set_string(v, &rest);
                count += 1;
            }
        });
    }
    let mut bad = None;
    visit_paths(doc, &mut |location, v| {
        if let (None, Some(path)) = (&bad, v.as_str()) {
            if let Err(source) = LogicalPath::new(path) {
                bad = Some(IrError::ConfigConvertPath { location: location.to_string(), source: source.into() });
            }
        }
    });
    if let Some(e) = bad {
        return Err(e);
    }
    retoken_chunks(doc)?;
    Ok((stripped, count))
}

fn meta_u32(doc: &DocumentMut, key: &str) -> Result<u32, IrError> {
    doc.get("meta")
        .and_then(|m| m.get(key))
        .and_then(Item::as_integer)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| IrError::ConfigConvertParse(format!("meta.{key} is missing or not a version number")))
}

/// Convert a configuration document to the current format.
///
/// A document below format 14 first loses its index-page keys. Every
/// document then gets each whitespace rule's `unless_next` as a
/// list of conditions (format 11 documents already hold lists) and its
/// whitespace configuration without `mode`. Formats 6 and 7 at schema 63
/// or 64 then get the new names, then logical paths; format 8 at schema 65
/// gets logical paths; formats 9 to 11 at schema 66, formats 11 and 12
/// at schema 67, format 12 at schema 68 or 69, and formats 13 and 14 at schema 70
/// have logical paths already and get the stamp. `strip_prefix` names the
/// directory to drop from the front of every path; `Some("")` drops
/// nothing, and `None` drops the first segment all paths share, refusing
/// paths that do not agree on one. Either way the result is stamped with
/// the current format and schema.
///
/// A document of the current format and schema is
/// [`Conversion::Unchanged`]; a newer format, and any other format or
/// schema, is refused.
pub fn convert_config(text: &str, strip_prefix: Option<&str>) -> Result<Conversion, IrError> {
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|e| IrError::ConfigConvertParse(e.to_string()))?;
    let format = meta_u32(&doc, "config_format_version")?;
    let schema = meta_u32(&doc, "schema_version")?;
    if format == CONFIG_FORMAT_VERSION && schema == SCHEMA_VERSION {
        return Ok(Conversion::Unchanged);
    }
    if format > CONFIG_FORMAT_VERSION {
        return Err(IrError::ConfigConvertTooNew { found_format: format, current_format: CONFIG_FORMAT_VERSION });
    }
    let Some(group) = super::error::convertible_config(format, schema) else {
        return Err(IrError::ConfigConvertUnsupported { found_format: format, found_schema: schema });
    };
    let (names, paths) = (group.renames, group.rewrites_paths);

    if format < 14 {
        drop_index_page_keys(&mut doc);
    }
    wrap_unless_next(&mut doc)?;
    replace_whitespace_mode(&mut doc);
    let had_profile = doc.get("project").and_then(|p| p.get("search_profile")).is_some();
    let had_realisations = !declared_realisation_names(&doc).is_empty();
    let (mut realisations, mut lifted_leftovers) = lift_text_from_attribute(&mut doc)?;
    let (mut places, profile_leftovers) = lift_search_profile(&mut doc, &mut realisations);
    lifted_leftovers.extend(profile_leftovers);
    if !had_profile && !had_realisations && !realisations.is_empty() {
        declare_tei_default(&mut doc, &mut places);
    }
    let rewritten = if names {
        let n = rewrite_views(&mut doc)?;
        check_table_names(&mut doc)?;
        n
    } else {
        0
    };
    let (stripped, stripped_paths) = if paths {
        rewrite_paths(&mut doc, strip_prefix)?
    } else {
        (None, 0)
    };
    if let Some(meta) = doc.get_mut("meta") {
        if let Some(item) = meta.get_mut("schema_version") {
            set_integer(item, i64::from(SCHEMA_VERSION));
        }
        if let Some(item) = meta.get_mut("config_format_version") {
            set_integer(item, i64::from(CONFIG_FORMAT_VERSION));
        }
    }

    let mut leftovers = lifted_leftovers;
    let needle = stripped.as_ref().map(|segment| format!("{segment}/"));
    walk_document(&doc, &mut |location, text, json_key| {
        if names {
            match json_key {
                Some(key) => scan_json_selectors(location, key, text, &mut leftovers),
                None => scan_css(location, text, &mut leftovers),
            }
        }
        if needle.as_ref().is_some_and(|n| starts_a_path(text, n)) {
            leftovers.push(Leftover { location: location.to_string(), token: text.to_string() });
        }
    });

    let text = doc.to_string();
    ConfigDoc::parse(&text).map_err(|e| IrError::ConfigConvertOutput(e.to_string()))?;
    Ok(Conversion::Rewritten {
        text,
        rewritten,
        stripped,
        stripped_paths,
        leftovers,
        realisations,
        places,
    })
}
