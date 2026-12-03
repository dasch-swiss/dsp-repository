//! ODD (One Document Does it all) parser
//!
//! Parses TEI ODD files to extract processing model specifications.

use std::collections::{HashMap, HashSet};
use std::fmt;

use datei_ports::LogicalPathError;
use indexmap::IndexMap;
use percent_encoding::percent_decode_str;
use roxmltree::{Document, Node};

use crate::core::{
    Behaviour, ElementSpec, Model, OddParseError, OutputRendition, ProcessingModel, RenditionScope, SpecMode,
};
use crate::files::{LogicalPath, ProjectFiles, ProjectFilesError};

/// A `schemaSpec/@source` that [`resolve_odd_chain`] skipped.
#[derive(Debug, Clone)]
pub struct OddWarning {
    /// The logical path of the ODD that declares the `@source`.
    pub child_odd: String,
    /// The `@source` as written.
    pub missing_parent: String,
    pub reason: OddSkip,
}

/// Why [`resolve_odd_chain`] skipped a `schemaSpec/@source`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OddSkip {
    /// It is a URL, such as the TEI P5 source.
    Url,
    /// Percent-decoded, it is not a relative logical path.
    NotALogicalPath,
    /// Resolved against the including ODD, it leaves the edition's root.
    LeavesRoot,
    /// It names no file of the layout.
    NotInLayout,
    /// It names an ODD already on the chain.
    Cycle,
}

impl fmt::Display for OddSkip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            OddSkip::Url => "a URL",
            OddSkip::NotALogicalPath => "not a relative path",
            OddSkip::LeavesRoot => "leaves the edition's root",
            OddSkip::NotInLayout => "not in the file layout",
            OddSkip::Cycle => "names an ODD already on the chain",
        })
    }
}

/// Parse an ODD file from XML string
pub fn parse_odd(xml: &str) -> Result<ProcessingModel, OddParseError> {
    let doc = Document::parse(xml)?;

    let schema_spec = doc
        .descendants()
        .find(|n| n.tag_name().name() == "schemaSpec")
        .ok_or(OddParseError::MissingSchemaSpec)?;

    let ident = schema_spec.attribute("ident").ok_or(OddParseError::MissingIdent)?.to_string();

    let source = schema_spec.attribute("source").map(String::from);

    let mut element_specs = IndexMap::new();

    for elem_spec in doc.descendants().filter(|n| n.tag_name().name() == "elementSpec") {
        if let Some(spec) = parse_element_spec(elem_spec)? {
            element_specs.insert(spec.ident.clone(), spec);
        }
    }

    Ok(ProcessingModel { ident, source, element_specs })
}

/// De-duplicate a `<model>` list while preserving the first occurrence
/// of every structurally-equal entry.
///
/// Why this exists: multiple ODD files in the same project routinely
/// re-declare the same elementSpec (e.g. `<elementSpec ident="hi"
/// mode="change">` in both `ehkka.odd` and `ehkka_zb.odd`). The
/// `Change` merge concatenates their `<model>` lists. Without dedup,
/// byte-identical models (same predicate, behaviour, outputRenditions,
/// params, css_class, pb_template, use_source_rendition) appear twice
/// and the downstream conflict analyser sees them as distinct
/// competing rules — emitting bloated `:not()` chains and duplicate
/// CSS rules.
///
/// Semantic invariant: under first-match-wins ODD evaluation two
/// identical models are equivalent to one (the second can never fire,
/// because the first always wins on the same predicate). Dedup is the
/// canonicalisation, not a behaviour change.
///
/// Complexity: O(n²) on the model count per elementSpec, bounded
/// small in practice (≤ a few dozen).
fn dedup_models_preserve_first(models: Vec<Model>) -> Vec<Model> {
    let mut seen: Vec<Model> = Vec::with_capacity(models.len());
    for m in models {
        if !seen.iter().any(|existing| existing == &m) {
            seen.push(m);
        }
    }
    seen
}

/// Merge multiple processing models together.
///
/// Later models override earlier ones (for elements with the same ident).
/// This is used to combine multiple ODD files listed in unit configuration.
///
/// For `Change`-mode merges, the resulting `<model>` list is
/// de-duplicated by structural equality (see
/// [`dedup_models_preserve_first`]). Duplicate models across ODD files
/// would otherwise pollute conflict analysis with phantom collisions.
pub fn merge_models(models: Vec<ProcessingModel>) -> ProcessingModel {
    if models.is_empty() {
        return ProcessingModel::new("merged".to_string());
    }

    let mut merged = ProcessingModel::new("merged".to_string());

    for model in models {
        for (ident, mut spec) in model.element_specs {
            match spec.mode {
                SpecMode::Delete => {
                    merged.element_specs.shift_remove(&ident);
                }
                SpecMode::Replace => {
                    // Defensive: a single ODD might in principle list the
                    // same model twice. Canonicalise on insert.
                    spec.models = dedup_models_preserve_first(spec.models);
                    merged.element_specs.insert(ident, spec);
                }
                SpecMode::Change => {
                    if let Some(existing) = merged.element_specs.get_mut(&ident) {
                        // Merge: new models prepend to existing
                        // (first-match-wins), then dedup so identical
                        // declarations across ODD files collapse.
                        let mut merged_models = spec.models;
                        merged_models.append(&mut existing.models.clone());
                        existing.models = dedup_models_preserve_first(merged_models);
                    } else {
                        // If element doesn't exist, treat as add.
                        spec.models = dedup_models_preserve_first(spec.models);
                        merged.element_specs.insert(ident, spec);
                    }
                }
                SpecMode::Add => {
                    spec.models = dedup_models_preserve_first(spec.models);
                    merged.element_specs.insert(ident, spec);
                }
            }
        }
    }

    merged
}

/// Resolves the ODD at `start` and the chain of ODDs its
/// `schemaSpec/@source` names, through `files`.
///
/// A `@source` is percent-decoded, then resolved against the including
/// ODD's logical path. A `@source` that is a URL, is not a logical path,
/// leaves the root, is not in the layout, or names an ODD already on
/// the chain is skipped: the chain ends there, and an [`OddWarning`]
/// names it.
///
/// Each ODD's `elementSpec`s apply over its parent's: `delete` removes
/// the parent's spec, `replace` and `add` set it, and `change` puts the
/// child's models before the parent's (first match wins), or adds the
/// spec when the parent has none.
pub fn resolve_odd_chain(
    files: &ProjectFiles,
    start: &LogicalPath,
) -> Result<(ProcessingModel, Vec<OddWarning>), OddParseError> {
    let mut visited = HashSet::new();
    let mut warnings = Vec::new();
    let model = resolve_chain_from(files, start, &mut visited, &mut warnings)?;
    Ok((model, warnings))
}

/// [`resolve_odd_chain`], logging each skipped `@source` once at warn
/// level with its reason.
///
/// A [`ProjectFilesError`] is an error, never a warning: a parent the
/// layout lists that cannot be read fails the chain.
pub fn resolve_odd_chain_logged(files: &ProjectFiles, start: &LogicalPath) -> Result<ProcessingModel, OddParseError> {
    let (model, warnings) = resolve_odd_chain(files, start)?;
    for warning in &warnings {
        tracing::warn!(
            odd = %warning.child_odd,
            source = %warning.missing_parent,
            reason = %warning.reason,
            "ODD @source skipped: {}; continuing without inheritance",
            warning.reason
        );
    }
    Ok(model)
}

/// The chain of the ODD at each of `paths`, in order, each resolved by
/// [`resolve_odd_chain_logged`].
///
/// A file the port cannot serve fails the load, naming it. An ODD
/// whose chain does not parse is logged once at warn level with its
/// path, and skipped.
pub fn load_odd_models<'a>(
    files: &ProjectFiles,
    paths: impl IntoIterator<Item = &'a LogicalPath>,
) -> Result<Vec<ProcessingModel>, ProjectFilesError> {
    let mut models = Vec::new();
    for path in paths {
        match resolve_odd_chain_logged(files, path) {
            Ok(model) => models.push(model),
            Err(OddParseError::Files(e)) => return Err(e),
            Err(e) => tracing::warn!(path = %path, error = %e, "ODD does not parse; skipped"),
        }
    }
    Ok(models)
}

fn resolve_chain_from(
    files: &ProjectFiles,
    path: &LogicalPath,
    visited: &mut HashSet<LogicalPath>,
    warnings: &mut Vec<OddWarning>,
) -> Result<ProcessingModel, OddParseError> {
    visited.insert(path.clone());

    let child_xml = files.read_text(path)?;
    let child_doc = Document::parse(&child_xml)?;

    let schema_spec = child_doc
        .descendants()
        .find(|n| n.tag_name().name() == "schemaSpec")
        .ok_or(OddParseError::MissingSchemaSpec)?;

    let mut merged_specs = IndexMap::new();

    // 1. The parent's chain, when @source names an ODD of the project.
    if let Some(source) = schema_spec.attribute("source") {
        match parent_odd(files, path, source, visited)? {
            Ok(parent) => {
                merged_specs = resolve_chain_from(files, &parent, visited, warnings)?.element_specs;
            }
            Err(reason) => {
                warnings.push(OddWarning {
                    child_odd: path.to_string(),
                    missing_parent: source.to_string(),
                    reason,
                });
            }
        }
    }

    // 2. Apply child's elementSpecs with mode semantics
    for elem_spec in child_doc.descendants().filter(|n| n.tag_name().name() == "elementSpec") {
        let ident = match elem_spec.attribute("ident") {
            Some(id) => id,
            None => continue,
        };
        let mode = elem_spec.attribute("mode").unwrap_or("add");

        match mode {
            "delete" => {
                merged_specs.shift_remove(ident);
            }
            "replace" => {
                if let Some(spec) = parse_element_spec(elem_spec)? {
                    merged_specs.insert(ident.to_string(), spec);
                }
            }
            "change" => {
                if let Some(existing) = merged_specs.get_mut(ident) {
                    if let Some(child_spec) = parse_element_spec(elem_spec)? {
                        // Merge: child models prepend to parent models (first-match-wins)
                        let mut merged_models = child_spec.models;
                        merged_models.append(&mut existing.models);
                        existing.models = merged_models;
                    }
                } else {
                    tracing::debug!("Element '{}' with mode='change' not found in parent, adding as new", ident);
                    if let Some(spec) = parse_element_spec(elem_spec)? {
                        merged_specs.insert(ident.to_string(), spec);
                    }
                }
            }
            _ => {
                // "add" or any unrecognized mode - treat as add
                if let Some(spec) = parse_element_spec(elem_spec)? {
                    merged_specs.insert(ident.to_string(), spec);
                }
            }
        }
    }

    let ident = schema_spec.attribute("ident").unwrap_or("unnamed").to_string();

    Ok(ProcessingModel {
        ident,
        source: schema_spec.attribute("source").map(String::from),
        element_specs: merged_specs,
    })
}

/// The ODD `source` names from the ODD at `child`, or why it is skipped.
fn parent_odd(
    files: &ProjectFiles,
    child: &LogicalPath,
    source: &str,
    visited: &HashSet<LogicalPath>,
) -> Result<Result<LogicalPath, OddSkip>, OddParseError> {
    if has_url_scheme(source) {
        return Ok(Err(OddSkip::Url));
    }
    let Ok(decoded) = percent_decode_str(source).decode_utf8() else {
        return Ok(Err(OddSkip::NotALogicalPath));
    };
    let parent = match child.join_relative(&decoded) {
        Ok(parent) => parent,
        Err(LogicalPathError::PathEscapesRoot { .. }) => return Ok(Err(OddSkip::LeavesRoot)),
        Err(_) => return Ok(Err(OddSkip::NotALogicalPath)),
    };
    if !files.contains(&parent) {
        return Ok(Err(OddSkip::NotInLayout));
    }
    if visited.contains(&parent) {
        return Ok(Err(OddSkip::Cycle));
    }
    Ok(Ok(parent))
}

/// Whether `s` starts with a URI scheme of two or more characters
/// (`https:`, `urn:`). A one-letter prefix is a drive letter.
fn has_url_scheme(s: &str) -> bool {
    let Some((scheme, _)) = s.split_once(':') else {
        return false;
    };
    scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Check if an element ident is a valid TEI element name.
///
/// Valid idents are simple element names like "hi", "persName", "TEI".
/// Invalid idents include XPath expressions, functions, or any special characters.
fn is_valid_element_ident(ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    !ident.contains('(')
        && !ident.contains(')')
        && !ident.contains('[')
        && !ident.contains(']')
        && !ident.contains('{')
        && !ident.contains('}')
        && !ident.contains(' ')
        && !ident.contains('/')
        && !ident.contains('@')
        && !ident.contains('$')
        && !ident.contains('*')
}

/// Parse a single elementSpec node
pub fn parse_element_spec(node: Node) -> Result<Option<ElementSpec>, OddParseError> {
    let ident = match node.attribute("ident") {
        Some(id) => id.to_string(),
        None => return Ok(None),
    };

    // Skip invalid element idents (XPath expressions, functions, etc.)
    if !is_valid_element_ident(&ident) {
        tracing::debug!("Skipping elementSpec with invalid ident: {}", ident);
        return Ok(None);
    }

    let mode = SpecMode::from_str(node.attribute("mode").unwrap_or("change"));

    let models: Vec<Model> = node
        .children()
        .filter(|n| n.tag_name().name() == "model")
        .filter_map(|n| parse_model(n).ok())
        .collect();

    Ok(Some(ElementSpec { ident, mode, models }))
}

/// Parse a single model node
fn parse_model(node: Node) -> Result<Model, OddParseError> {
    let behaviour = Behaviour::from_str(node.attribute("behaviour").unwrap_or("inline"));

    let predicate = node.attribute("predicate").map(String::from);
    let output = node.attribute("output").map(String::from);
    let css_class = node.attribute("cssClass").map(String::from);

    let output_renditions = node
        .children()
        .filter(|n| n.tag_name().name() == "outputRendition")
        .map(|n| {
            let scope = n.attribute("scope").and_then(RenditionScope::from_str);
            OutputRendition { css: n.text().unwrap_or("").trim().to_string(), scope }
        })
        .collect();

    let params: HashMap<String, String> = node
        .children()
        .filter(|n| n.tag_name().name() == "param")
        .filter_map(|n| {
            let name = n.attribute("name")?;
            let value = n.attribute("value")?;
            Some((name.to_string(), value.to_string()))
        })
        .collect();

    // TEI Publisher extensions (report-only)
    let pb_template = node
        .children()
        .find(|n| n.tag_name().name() == "template")
        .and_then(|n| n.text())
        .map(String::from);

    let use_source_rendition = node.attribute("useSourceRendition") == Some("true");

    Ok(Model {
        behaviour,
        predicate,
        output,
        css_class,
        output_renditions,
        params,
        pb_template,
        use_source_rendition,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_simple_odd() {
        let odd = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="test">
                    <elementSpec ident="p" mode="change">
                        <model behaviour="paragraph"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        let model = parse_odd(odd).unwrap();
        assert_eq!(model.ident, "test");
        assert!(model.element_specs.contains_key("p"));

        let p_spec = model.element_specs.get("p").unwrap();
        assert_eq!(p_spec.models[0].behaviour, Behaviour::Paragraph);
    }

    #[test]
    fn parse_odd_with_css_class() {
        let odd = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="test">
                    <elementSpec ident="persName" mode="change">
                        <model behaviour="inline" cssClass="entity person"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        let model = parse_odd(odd).unwrap();
        let spec = model.element_specs.get("persName").unwrap();
        assert_eq!(spec.models[0].css_class, Some("entity person".to_string()));
    }

    #[test]
    fn parse_odd_with_output_rendition() {
        let odd = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="test">
                    <elementSpec ident="pb" mode="change">
                        <model behaviour="inline">
                            <outputRendition scope="after">
                                content: '|';
                            </outputRendition>
                        </model>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        let model = parse_odd(odd).unwrap();
        let spec = model.element_specs.get("pb").unwrap();
        assert_eq!(spec.models[0].output_renditions.len(), 1);
        assert_eq!(spec.models[0].output_renditions[0].scope, Some(RenditionScope::After));
    }

    #[test]
    fn parse_odd_with_predicate() {
        let odd = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="test">
                    <elementSpec ident="seg" mode="change">
                        <model behaviour="inline" predicate="@type='verse'" cssClass="verse"/>
                        <model behaviour="inline"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        let model = parse_odd(odd).unwrap();
        let spec = model.element_specs.get("seg").unwrap();
        assert_eq!(spec.models.len(), 2);
        assert_eq!(spec.models[0].predicate, Some("@type='verse'".to_string()));
        assert!(spec.models[1].predicate.is_none());
    }

    #[test]
    fn test_merge_models_basic() {
        // First model with element "p"
        let odd1 = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="base">
                    <elementSpec ident="p" mode="add">
                        <model behaviour="paragraph"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        // Second model with element "subst" (like parzival.odd)
        let odd2 = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="parzival">
                    <elementSpec ident="subst" mode="add">
                        <model behaviour="inline" cssClass="subst"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        let model1 = parse_odd(odd1).unwrap();
        let model2 = parse_odd(odd2).unwrap();

        let merged = merge_models(vec![model1, model2]);

        // Both elements should be present
        assert!(merged.element_specs.contains_key("p"), "Expected p element");
        assert!(merged.element_specs.contains_key("subst"), "Expected subst element");

        // Verify cssClass from subst
        let subst_spec = merged.element_specs.get("subst").unwrap();
        assert_eq!(subst_spec.models[0].css_class, Some("subst".to_string()));
    }

    #[test]
    fn test_merge_models_override() {
        // First model with element "p" as paragraph
        let odd1 = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="base">
                    <elementSpec ident="p" mode="add">
                        <model behaviour="paragraph"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        // Second model replaces "p" as block
        let odd2 = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="override">
                    <elementSpec ident="p" mode="replace">
                        <model behaviour="block"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        let model1 = parse_odd(odd1).unwrap();
        let model2 = parse_odd(odd2).unwrap();

        let merged = merge_models(vec![model1, model2]);

        let p_spec = merged.element_specs.get("p").unwrap();
        // Should have been replaced with block
        assert_eq!(p_spec.models[0].behaviour, Behaviour::Block);
    }

    #[test]
    fn test_merge_models_delete() {
        let odd1 = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="base">
                    <elementSpec ident="p" mode="add">
                        <model behaviour="paragraph"/>
                    </elementSpec>
                    <elementSpec ident="div" mode="add">
                        <model behaviour="block"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        let odd2 = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="delete">
                    <elementSpec ident="p" mode="delete"/>
                </schemaSpec>
            </TEI>
        "#;

        let model1 = parse_odd(odd1).unwrap();
        let model2 = parse_odd(odd2).unwrap();

        let merged = merge_models(vec![model1, model2]);

        // p should be deleted, div should remain
        assert!(!merged.element_specs.contains_key("p"), "p should have been deleted");
        assert!(merged.element_specs.contains_key("div"));
    }

    #[test]
    fn test_merge_models_change_fallback_to_add() {
        // When mode="change" is used but the element doesn't exist in parent,
        // it should be treated as "add" instead of being silently dropped.
        // This handles the case where parent ODD is missing.

        // First model has only "p"
        let odd1 = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="base">
                    <elementSpec ident="p" mode="add">
                        <model behaviour="paragraph"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        // Second model tries to "change" element "del" which doesn't exist
        let odd2 = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="parzival">
                    <elementSpec ident="del" mode="change">
                        <model behaviour="inline" cssClass="deleted"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        let model1 = parse_odd(odd1).unwrap();
        let model2 = parse_odd(odd2).unwrap();

        let merged = merge_models(vec![model1, model2]);

        // "del" should be added even though mode="change" and it didn't exist
        assert!(
            merged.element_specs.contains_key("del"),
            "del element should be added when mode='change' but element doesn't exist"
        );

        let del_spec = merged.element_specs.get("del").unwrap();
        assert_eq!(
            del_spec.models[0].css_class,
            Some("deleted".to_string()),
            "cssClass should be preserved"
        );
        assert_eq!(del_spec.models[0].behaviour, Behaviour::Inline);
    }

    #[test]
    fn a_url_scheme_has_two_or_more_characters() {
        assert!(has_url_scheme("https://tei-c.org/tei_simplePrint.odd"));
        assert!(has_url_scheme("urn:x-tei:odd"));
        assert!(!has_url_scheme("C:/odd/tei.odd"));
        assert!(!has_url_scheme("../tei.odd"));
        assert!(!has_url_scheme("odd/a:b.odd"));
    }

    #[test]
    fn test_is_valid_element_ident() {
        // Valid TEI element names
        assert!(is_valid_element_ident("hi"));
        assert!(is_valid_element_ident("persName"));
        assert!(is_valid_element_ident("TEI"));
        assert!(is_valid_element_ident("del"));
        assert!(is_valid_element_ident("teiHeader"));

        // Invalid idents (XPath expressions, functions, etc.)
        assert!(!is_valid_element_ident("node()"));
        assert!(!is_valid_element_ident("element()"));
        assert!(!is_valid_element_ident("text()"));
        assert!(!is_valid_element_ident("del[@rend='erased']"));
        assert!(!is_valid_element_ident(""));
        assert!(!is_valid_element_ident("*"));
        assert!(!is_valid_element_ident("foo/bar"));
        assert!(!is_valid_element_ident("foo bar"));
        assert!(!is_valid_element_ident("@attr"));
        assert!(!is_valid_element_ident("$variable"));
    }

    #[test]
    fn test_parse_odd_skips_invalid_idents() {
        let odd = r#"
            <TEI xmlns="http://www.tei-c.org/ns/1.0">
                <schemaSpec ident="test">
                    <elementSpec ident="p" mode="change">
                        <model behaviour="paragraph"/>
                    </elementSpec>
                    <elementSpec ident="node()" mode="change">
                        <model behaviour="inline"/>
                    </elementSpec>
                    <elementSpec ident="element()" mode="change">
                        <model behaviour="inline"/>
                    </elementSpec>
                    <elementSpec ident="hi" mode="change">
                        <model behaviour="inline"/>
                    </elementSpec>
                </schemaSpec>
            </TEI>
        "#;

        let model = parse_odd(odd).unwrap();

        // Valid elements should be present
        assert!(model.element_specs.contains_key("p"), "p should be parsed");
        assert!(model.element_specs.contains_key("hi"), "hi should be parsed");

        // Invalid idents should be skipped
        assert!(!model.element_specs.contains_key("node()"), "node() should be skipped");
        assert!(!model.element_specs.contains_key("element()"), "element() should be skipped");
    }
}
