//! A view's structured fields: what the operator declares under
//! `finder.fields` as a JSON list. A field is an entity condition (the
//! element, attribute and ancestor a value is found at), where the value is
//! read from, its type and four flags. Only the definition and its checks
//! live here.

use std::collections::HashSet;

use icu_locale_core::Locale;
use serde::Deserialize;

use super::search_profile::{valid_name, AttrPredicate};
use super::search_result_sets::{valid_id, EntityCondition};
use super::CoreError;

/// The type of a field's values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Text,
    Date,
    Number,
}

impl std::fmt::Display for FieldType {
    /// The name as the configuration spells it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            FieldType::Text => "text",
            FieldType::Date => "date",
            FieldType::Number => "number",
        })
    }
}

/// Where a field's value is read from.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldValue {
    /// The value of this attribute on the matched element.
    Attribute(String),
    /// A date field only: the dates of these attributes on the matched
    /// element, in order; the first that gives a start is the start, the
    /// first that gives an end the end (`notBefore` and `from` give only a
    /// start, `notAfter` and `to` only an end, any other both). So
    /// `["when", "notBefore", "notAfter"]` reads `@when`, else the pair.
    Attributes(Vec<String>),
    /// The text of the matched element.
    Text,
}

/// One field of a view.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "FieldWire")]
pub struct FieldDef {
    /// `[a-z0-9-]+`, unique per view.
    pub id: String,
    /// Display name, unique per view.
    pub name: String,
    pub field_type: FieldType,
    /// The element a value is read from; its `label` is `None`.
    pub condition: EntityCondition,
    pub value: FieldValue,
    /// A validated regular expression applied to the value: capture group 1,
    /// else the whole match.
    pub regex: Option<String>,
    /// A BCP 47 locale; present exactly for a text field that is filterable
    /// or sortable.
    pub collation: Option<String>,
    pub filterable: bool,
    pub sortable: bool,
    pub shown: bool,
}

/// A field as stored: the condition's members flat beside the field's own.
/// `serde(flatten)` cannot refuse unknown fields, so they are spelled out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldWire {
    id: String,
    name: String,
    #[serde(rename = "type")]
    field_type: FieldType,
    element: String,
    #[serde(default)]
    attr: Option<AttrPredicate>,
    #[serde(default)]
    ancestor: Option<String>,
    #[serde(default)]
    ancestor_attr: Option<AttrPredicate>,
    value: FieldValue,
    #[serde(default)]
    regex: Option<String>,
    #[serde(default)]
    collation: Option<String>,
    /// Accepted and ignored.
    #[serde(default, rename = "searchable")]
    _searchable: Option<serde::de::IgnoredAny>,
    filterable: bool,
    sortable: bool,
    shown: bool,
}

impl TryFrom<FieldWire> for FieldDef {
    type Error = String;

    fn try_from(wire: FieldWire) -> Result<Self, String> {
        if !valid_id(&wire.id) {
            return Err("id must match [a-z0-9-]+".into());
        }
        if wire.name.trim().is_empty() {
            return Err("name is empty".into());
        }
        let condition = EntityCondition {
            element: wire.element,
            attr: wire.attr,
            ancestor: wire.ancestor,
            ancestor_attr: wire.ancestor_attr,
            label: None,
        }
        .validated()?;
        match (&wire.value, wire.field_type) {
            (FieldValue::Attribute(name), _) if !valid_name(name) => {
                return Err(format!("invalid value attribute name {name:?}"));
            }
            (FieldValue::Text, FieldType::Date) => {
                return Err("a date field must read an attribute".into());
            }
            (FieldValue::Attributes(_), FieldType::Text | FieldType::Number) => {
                return Err("only a date field reads several attributes".into());
            }
            (FieldValue::Attributes(names), FieldType::Date) => {
                if names.is_empty() {
                    return Err("attributes is empty".into());
                }
                for (i, name) in names.iter().enumerate() {
                    if !valid_name(name) || name == "xml:id" {
                        return Err(format!("invalid value attribute name {name:?}"));
                    }
                    if names[..i].contains(name) {
                        return Err(format!("attribute {name:?} is listed twice"));
                    }
                }
            }
            _ => {}
        }
        if let Some(regex) = &wire.regex {
            regex::Regex::new(regex).map_err(|e| format!("invalid regex: {e}"))?;
        }
        let needs_collation = wire.field_type == FieldType::Text && (wire.filterable || wire.sortable);
        match &wire.collation {
            None if needs_collation => {
                return Err("a filterable or sortable text field needs a collation".into());
            }
            Some(_) if !needs_collation => {
                return Err("only a filterable or sortable text field takes a collation".into());
            }
            Some(collation) if collation.parse::<Locale>().is_err() => {
                return Err(format!("the collation {collation:?} is no locale"));
            }
            _ => {}
        }
        Ok(FieldDef {
            id: wire.id,
            name: wire.name,
            field_type: wire.field_type,
            condition,
            value: wire.value,
            regex: wire.regex,
            collation: wire.collation,
            filterable: wire.filterable,
            sortable: wire.sortable,
            shown: wire.shown,
        })
    }
}

fn invalid(view: &str, problem: String) -> CoreError {
    CoreError::InvalidConfig(format!("view {view:?}: finder.fields: {problem}"))
}

/// Parse a view's stored JSON list and check it as a whole. Every refusal
/// names the view and, where it can be identified, the field (by id, else by
/// list index).
pub fn parse_fields_syntax(view: &str, json: &str) -> Result<Vec<FieldDef>, CoreError> {
    let values: Vec<serde_json::Value> =
        serde_json::from_str(json).map_err(|e| invalid(view, format!("not a valid list: {e}")))?;
    let mut fields = Vec::with_capacity(values.len());
    for (index, value) in values.into_iter().enumerate() {
        let which = match value.get("id").and_then(|v| v.as_str()) {
            Some(id) => format!("field {id:?} (entry {index})"),
            None => format!("entry {index}"),
        };
        let field: FieldDef = serde_json::from_value(value).map_err(|e| invalid(view, format!("{which}: {e}")))?;
        fields.push(field);
    }
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for field in &fields {
        let bad = |problem: String| invalid(view, format!("field {:?}: {problem}", field.id));
        if !ids.insert(field.id.as_str()) {
            return Err(bad("id is used twice".into()));
        }
        if !names.insert(field.name.as_str()) {
            return Err(bad(format!("name {:?} is used twice", field.name)));
        }
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"[
      {"id": "date", "name": "Datum", "type": "date",
       "element": "date", "ancestor": "correspAction",
       "ancestor_attr": {"name": "type", "equals": "sent"},
       "value": {"attribute": "when"},
       "filterable": true, "sortable": true, "shown": true},
      {"id": "correspondent", "name": "Korrespondenz", "type": "text",
       "element": "persName", "ancestor": "correspAction",
       "value": "text", "collation": "de",
       "filterable": true, "sortable": true, "shown": true}
    ]"#;

    /// One field of `kind` with the given members spliced in after the
    /// element; flags are filterable, sortable and shown.
    fn field(id: &str, name: &str, kind: &str, value: &str, extra: &str) -> String {
        format!(
            r#"{{"id":"{id}","name":"{name}","type":"{kind}","element":"p","value":{value},
            "filterable":false,"sortable":false,"shown":true{extra}}}"#
        )
    }

    fn text(extra: &str) -> String {
        format!("[{}]", field("a", "A", "text", r#""text""#, extra))
    }

    fn err(json: &str) -> String {
        match parse_fields_syntax("briefe", json) {
            Err(CoreError::InvalidConfig(m)) => m,
            other => panic!("{json}: expected InvalidConfig, got {other:?}"),
        }
    }

    #[test]
    fn a_searchable_member_of_any_json_value_is_accepted() {
        for value in [r#""yes""#, "null", "true", "3"] {
            let extra = format!(r#","searchable":{value}"#);
            assert_eq!(parse_fields_syntax("briefe", &text(&extra)).unwrap().len(), 1);
        }
    }

    #[test]
    fn the_example_is_accepted() {
        let fields = parse_fields_syntax("briefe", EXAMPLE).unwrap();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].field_type, FieldType::Date);
        assert_eq!(fields[0].value, FieldValue::Attribute("when".into()));
        assert_eq!(
            fields[0].condition.ancestor_attr,
            Some(AttrPredicate { name: "type".into(), equals: Some("sent".into()) })
        );
        assert_eq!(fields[0].condition.label, None);
        assert_eq!(fields[1].value, FieldValue::Text);
        assert_eq!(fields[1].collation.as_deref(), Some("de"));
    }

    #[test]
    fn refusals_name_the_view_and_the_field() {
        let list = |fields: &[String]| format!("[{}]", fields.join(","));
        let attr = r#"{"attribute":"when"}"#;
        let sortable = |json: String| json.replace(r#""sortable":false"#, r#""sortable":true"#);
        let cases: Vec<(String, &str)> = vec![
            (list(&[field("Bad", "A", "text", r#""text""#, "")]), r#"field "Bad""#),
            (list(&[field("", "A", "text", r#""text""#, "")]), r#"field """#),
            (list(&[field("a b", "A", "text", r#""text""#, "")]), r#"field "a b""#),
            (
                list(&[field("a", "  ", "text", r#""text""#, "")]),
                r#"field "a" (entry 0): name is empty"#,
            ),
            (
                list(&[
                    field("a", "A", "text", r#""text""#, ""),
                    field("a", "B", "text", r#""text""#, ""),
                ]),
                r#"field "a": id is used twice"#,
            ),
            (
                list(&[
                    field("a", "A", "text", r#""text""#, ""),
                    field("b", "A", "text", r#""text""#, ""),
                ]),
                r#"field "b": name"#,
            ),
            (list(&[field("a", "A", "bogus", r#""text""#, "")]), r#"field "a""#),
            (text(r#","colour":"red""#), r#"field "a""#),
            (
                text(r#","ancestor_attr":{"name":"type"}"#),
                r#"field "a" (entry 0): an ancestor attribute needs an ancestor"#,
            ),
            (text(r#","regex":"(""#), r#"field "a" (entry 0): invalid regex"#),
            (
                text("").replace(r#""filterable":false"#, r#""filterable":true"#),
                r#"field "a" (entry 0): a filterable or sortable text field needs a collation"#,
            ),
            (
                list(&[field("d", "D", "date", attr, r#","collation":"de""#)]),
                r#"field "d" (entry 0): only a filterable or sortable text field takes a collation"#,
            ),
            (
                text(r#","collation":"de""#),
                r#"field "a" (entry 0): only a filterable or sortable text field takes a collation"#,
            ),
            (
                sortable(text(r#","collation":"not a locale""#)),
                r#"field "a" (entry 0): the collation"#,
            ),
            (
                list(&[field("d", "D", "number", r#"{"attributes":["n"]}"#, "")]),
                r#"field "d" (entry 0): only a date field reads several attributes"#,
            ),
            (
                list(&[field("d", "D", "date", r#"{"attributes":[]}"#, "")]),
                r#"field "d" (entry 0): attributes is empty"#,
            ),
            (
                list(&[field("d", "D", "date", r#"{"attributes":["when","when"]}"#, "")]),
                r#"field "d" (entry 0): attribute "when" is listed twice"#,
            ),
            (
                list(&[field("d", "D", "date", r#""text""#, "")]),
                r#"field "d" (entry 0): a date field must read an attribute"#,
            ),
            (r#"[{"name":"A"}]"#.into(), "entry 0"),
        ];
        for (json, fragment) in &cases {
            let m = err(json);
            assert!(m.contains(r#"view "briefe""#), "{json}: {m}");
            assert!(m.contains(fragment), "{json}: {m}");
        }
    }

    #[test]
    fn a_regex_without_a_group_is_accepted() {
        let fields = parse_fields_syntax("v", &text(r#","regex":"[0-9]+""#)).unwrap();
        assert_eq!(fields[0].regex.as_deref(), Some("[0-9]+"));
    }

    #[test]
    fn data_after_the_list_is_refused() {
        let m = err(&format!("{} []", text("")));
        assert!(m.contains(r#"view "briefe""#) && m.contains("not a valid list"), "{m}");
    }
}
