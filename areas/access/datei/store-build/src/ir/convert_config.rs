//! Configuration converter: brings a configuration document to format 15
//! in up to five steps, run in order in one call. The whitespace rule step
//! changes nothing in a format 11 document, and the whitespace
//! configuration step nothing in a format 12 one. At schema 66 a format 9
//! or 10 document gets both whitespace steps and the stamp; at schema 66
//! or 67 a format 11 document gets the whitespace configuration step and
//! the stamp; at schema 67 to 69 a format 12 document, and at schema 70
//! a format 13 or 14 one, gets the stamp.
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
    },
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
    let (names, paths) = match (format, schema) {
        (6 | 7, 63 | 64) => (true, true),
        (8, 65) => (false, true),
        (9..=11, 66) | (11 | 12, 67) | (12, 68 | 69) | (13 | 14, 70) => (false, false),
        _ => return Err(IrError::ConfigConvertUnsupported { found_format: format, found_schema: schema }),
    };

    if format < 14 {
        drop_index_page_keys(&mut doc);
    }
    wrap_unless_next(&mut doc)?;
    replace_whitespace_mode(&mut doc);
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

    let mut leftovers = Vec::new();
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
    Ok(Conversion::Rewritten { text, rewritten, stripped, stripped_paths, leftovers })
}
