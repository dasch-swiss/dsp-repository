//! Per-view whitespace rules: normalisation and compilation.
//!
//! [`normalize`] trims fields, drops empty ones and lowercases `look_past`
//! entries. [`compile`] parses the selectors and compiles the regexes, which
//! validates a normalised list.
//!
//! [`apply_whitespace_rules`] applies compiled rules to a render-event stream.

use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::config::{UnlessNext, WhitespaceRule};
use crate::ir::text_collapse::Collapsed;
use crate::ir::{NodeId, RenderEvent};
use crate::prefix::TEI_PREFIX;
use crate::processing::selector_match::{matches, parse, NodeFacts, ParsedSelector};

/// A rule rejected by [`compile`] or [`normalize`].
#[derive(Debug, Clone, thiserror::Error)]
#[error("whitespace rule {index}: {message}")]
pub struct WhitespaceRuleError {
    /// 0-based position of the rule in the submitted list.
    pub index: usize,
    pub message: String,
}

impl WhitespaceRuleError {
    fn new(index: usize, message: impl Into<String>) -> Self {
        Self { index, message: message.into() }
    }
}

/// A rule list with selectors parsed and regexes compiled.
#[derive(Debug, Clone, Default)]
pub struct WhitespaceRules {
    rules: Vec<CompiledRule>,
}

impl WhitespaceRules {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn rules(&self) -> &[CompiledRule] {
        &self.rules
    }
}

/// One compiled [`WhitespaceRule`].
#[derive(Debug, Clone)]
pub struct CompiledRule {
    pub after: ParsedSelector,
    pub unless_own_text: Option<Regex>,
    pub unless_next: Vec<CompiledUnlessNext>,
    pub look_past: Vec<String>,
}

/// Compiled [`UnlessNext`].
#[derive(Debug, Clone)]
pub struct CompiledUnlessNext {
    pub selector: Option<ParsedSelector>,
    pub text: Option<Regex>,
}

fn compile_regex(index: usize, field: &str, pattern: &str) -> Result<Regex, WhitespaceRuleError> {
    Regex::new(pattern).map_err(|e| WhitespaceRuleError::new(index, format!("invalid regex in {field}: {e}")))
}

fn compile_selector(index: usize, field: &str, selector: &str) -> Result<ParsedSelector, WhitespaceRuleError> {
    parse(selector).map_err(|e| WhitespaceRuleError::new(index, format!("invalid selector in {field}: {e}")))
}

/// Parse the selectors and compile the regexes of `rules`.
pub fn compile(rules: &[WhitespaceRule]) -> Result<WhitespaceRules, WhitespaceRuleError> {
    let mut out = Vec::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        let after = compile_selector(index, "after", &rule.after)?;
        let unless_own_text = rule
            .unless_own_text
            .as_deref()
            .map(|p| compile_regex(index, "unless_own_text", p))
            .transpose()?;
        let unless_next = rule
            .unless_next
            .iter()
            .enumerate()
            .map(|(m, u)| {
                Ok::<_, WhitespaceRuleError>(CompiledUnlessNext {
                    selector: u
                        .selector
                        .as_deref()
                        .map(|s| compile_selector(index, &format!("unless_next[{m}].selector"), s))
                        .transpose()?,
                    text: u
                        .text
                        .as_deref()
                        .map(|p| compile_regex(index, &format!("unless_next[{m}].text"), p))
                        .transpose()?,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        out.push(CompiledRule {
            after,
            unless_own_text,
            unless_next,
            look_past: rule.look_past.clone(),
        });
    }
    Ok(WhitespaceRules { rules: out })
}

fn trimmed_non_empty(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Trim and clean `rules`: empty fields are dropped, `look_past` entries are
/// lowercased, an empty `after` or a `tei-` prefixed `look_past` entry is
/// rejected. Selectors and regexes are checked by [`compile`].
pub fn normalize(rules: Vec<WhitespaceRule>) -> Result<Vec<WhitespaceRule>, WhitespaceRuleError> {
    let mut out = Vec::with_capacity(rules.len());
    for (index, rule) in rules.into_iter().enumerate() {
        let after = rule.after.trim().to_string();
        if after.is_empty() {
            return Err(WhitespaceRuleError::new(index, "`after` is required"));
        }
        let unless_next = rule
            .unless_next
            .into_iter()
            .filter_map(|u| {
                let selector = trimmed_non_empty(u.selector);
                let text = trimmed_non_empty(u.text);
                if selector.is_none() && text.is_none() {
                    None
                } else {
                    Some(UnlessNext { selector, text })
                }
            })
            .collect();
        let mut look_past = Vec::new();
        for entry in rule.look_past {
            let entry = entry.trim().to_ascii_lowercase();
            if entry.is_empty() {
                continue;
            }
            if entry.starts_with(TEI_PREFIX) {
                return Err(WhitespaceRuleError::new(
                    index,
                    format!("look_past entry `{entry}` must be an element name without the `{TEI_PREFIX}` prefix"),
                ));
            }
            look_past.push(entry);
        }
        out.push(WhitespaceRule {
            after,
            unless_own_text: trimmed_non_empty(rule.unless_own_text),
            unless_next,
            look_past,
        });
    }
    Ok(out)
}

/// The next sibling of an element, as `unless_next` sees it.
enum Sibling {
    /// An `Open` at this event index.
    Element(usize),
    Text(String),
}

fn printed_text(event: &RenderEvent) -> Option<&str> {
    match event {
        RenderEvent::Text { text, .. } | RenderEvent::LabelInsert { text } => Some(text),
        _ => None,
    }
}

fn node_facts(event: &RenderEvent, markers: &HashMap<NodeId, Vec<String>>) -> Option<NodeFacts> {
    let RenderEvent::Open { node_id, name, attrs, .. } = event else {
        return None;
    };
    Some(NodeFacts::from_open(name, attrs, markers.get(node_id)))
}

/// The printed text between an `Open` and its `Close`, across nested elements,
/// leaving out the subtrees of the elements in `absent`.
fn own_text(
    events: &[RenderEvent],
    partner: &[Option<usize>],
    absent: &HashSet<NodeId>,
    open: usize,
    close: usize,
) -> String {
    let mut out = String::new();
    let mut i = open + 1;
    while i < close {
        match &events[i] {
            RenderEvent::Open { node_id, .. } if absent.contains(node_id) => {
                i = partner[i].map_or(close, |end| (end + 1).min(close));
                continue;
            }
            event => out.extend(printed_text(event)),
        }
        i += 1;
    }
    out
}

/// The first item after `close` at the same depth, skipping whitespace-only
/// text, the subtrees of `look_past` elements and the elements in `absent`.
fn next_sibling(
    events: &[RenderEvent],
    partner: &[Option<usize>],
    absent: &HashSet<NodeId>,
    close: usize,
    look_past: &[String],
) -> Option<Sibling> {
    let mut i = close + 1;
    while let Some(event) = events.get(i) {
        match event {
            RenderEvent::Open { node_id, name, .. } => {
                if absent.contains(node_id) || look_past.iter().any(|p| p.eq_ignore_ascii_case(name)) {
                    i = partner[i]? + 1;
                } else {
                    return Some(Sibling::Element(i));
                }
            }
            RenderEvent::Close { .. } => return None,
            RenderEvent::Space | RenderEvent::IiifImages { .. } => i += 1,
            RenderEvent::Text { text, .. } | RenderEvent::LabelInsert { text } => {
                if text.trim().is_empty() {
                    i += 1;
                } else {
                    return Some(Sibling::Text(text.clone()));
                }
            }
        }
    }
    None
}

fn unless_next_holds(
    unless: &CompiledUnlessNext,
    sibling: Option<&Sibling>,
    element_text: Option<&str>,
    events: &[RenderEvent],
    markers: &HashMap<NodeId, Vec<String>>,
) -> bool {
    match sibling {
        None => false,
        Some(Sibling::Text(text)) => {
            unless.selector.is_none() && unless.text.as_ref().is_some_and(|re| re.is_match(text))
        }
        Some(Sibling::Element(open)) => {
            let selector_holds = unless.selector.as_ref().is_none_or(|selector| {
                node_facts(&events[*open], markers).is_some_and(|facts| matches(selector, &facts))
            });
            selector_holds
                && unless
                    .text
                    .as_ref()
                    .is_none_or(|re| element_text.is_some_and(|text| re.is_match(text)))
        }
    }
}

/// Whether any `unless_next` condition of `rule` holds for the sibling after
/// `close`. The sibling and its printed text are found once per rule.
fn next_suppresses(
    rule: &CompiledRule,
    events: &[RenderEvent],
    partner: &[Option<usize>],
    markers: &HashMap<NodeId, Vec<String>>,
    absent: &HashSet<NodeId>,
    close: usize,
) -> bool {
    if rule.unless_next.is_empty() {
        return false;
    }
    let sibling = next_sibling(events, partner, absent, close, &rule.look_past);
    let element_text = match &sibling {
        Some(Sibling::Element(open)) if rule.unless_next.iter().any(|u| u.text.is_some()) => {
            partner[*open].map(|end| own_text(events, partner, absent, *open, end))
        }
        _ => None,
    };
    rule.unless_next
        .iter()
        .any(|unless| unless_next_holds(unless, sibling.as_ref(), element_text.as_deref(), events, markers))
}

/// Whether some rule matching the element opened at `open` and closed at
/// `close` is not suppressed.
fn wants_space(
    rules: &WhitespaceRules,
    events: &[RenderEvent],
    partner: &[Option<usize>],
    markers: &HashMap<NodeId, Vec<String>>,
    absent: &HashSet<NodeId>,
    open: usize,
    close: usize,
) -> bool {
    let RenderEvent::Open { name, .. } = &events[open] else {
        return false;
    };
    let named: Vec<&CompiledRule> = rules
        .rules()
        .iter()
        .filter(|r| r.after.element().eq_ignore_ascii_case(name))
        .collect();
    if named.is_empty() {
        return false;
    }
    let Some(facts) = node_facts(&events[open], markers) else {
        return false;
    };
    let matching: Vec<&CompiledRule> = named.into_iter().filter(|r| matches(&r.after, &facts)).collect();
    let own = if matching.iter().any(|r| r.unless_own_text.is_some()) {
        own_text(events, partner, absent, open, close)
    } else {
        String::new()
    };
    matching.into_iter().any(|rule| {
        let own_suppresses = rule.unless_own_text.as_ref().is_some_and(|re| re.is_match(&own));
        !own_suppresses && !next_suppresses(rule, events, partner, markers, absent, close)
    })
}

/// `partners(events)[i]` is the matching `Close` of an `Open` and the
/// matching `Open` of a `Close`; `None` for any other event or an unmatched
/// one.
pub fn partners(events: &[RenderEvent]) -> Vec<Option<usize>> {
    let mut partner: Vec<Option<usize>> = vec![None; events.len()];
    let mut stack = Vec::new();
    for (i, event) in events.iter().enumerate() {
        match event {
            RenderEvent::Open { .. } => stack.push(i),
            RenderEvent::Close { .. } => {
                if let Some(open) = stack.pop() {
                    partner[open] = Some(i);
                    partner[i] = Some(open);
                }
            }
            _ => {}
        }
    }
    partner
}

/// `mask[i]`: event `i` lies inside the subtree of an element in `absent`.
pub fn absent_mask(events: &[RenderEvent], partner: &[Option<usize>], absent: &HashSet<NodeId>) -> Vec<bool> {
    let mut dead = vec![false; events.len()];
    if absent.is_empty() {
        return dead;
    }
    for (i, event) in events.iter().enumerate() {
        if let RenderEvent::Open { node_id, .. } = event {
            if absent.contains(node_id) && !dead[i] {
                let end = partner[i].unwrap_or(events.len() - 1);
                dead[i..=end].fill(true);
            }
        }
    }
    dead
}

/// Insert a [`RenderEvent::Space`] after the `Close` of every element for which
/// a rule asks for one and no whitespace already separates the printed text
/// on either side. Returns `events` unchanged when `rules` is empty.
///
/// `absent` holds the elements that print nothing: those whose content
/// substitution removed and those the selected level does not display. Every scan
/// treats their subtrees as not there: the next-sibling lookahead looks past
/// them as it does past a `look_past` element, their text and gaps count for
/// nothing, and no rule adds a space after their close.
pub fn apply_whitespace_rules(
    events: Vec<RenderEvent>,
    rules: &WhitespaceRules,
    markers: &HashMap<NodeId, Vec<String>>,
    absent: &HashSet<NodeId>,
) -> Vec<RenderEvent> {
    if rules.is_empty() {
        return events;
    }

    let partner = partners(&events);

    let dead = absent_mask(&events, &partner, absent);

    // `next_is_space[i]`: the first printed character at or after event `i`
    // is whitespace.
    let mut next_is_space = vec![false; events.len() + 1];
    for (i, event) in events.iter().enumerate().rev() {
        next_is_space[i] = if dead[i] {
            next_is_space[i + 1]
        } else {
            match event {
                RenderEvent::Space => true,
                _ => match printed_text(event).and_then(|t| t.chars().next()) {
                    Some(c) => c.is_whitespace(),
                    None => next_is_space[i + 1],
                },
            }
        };
    }

    let mut insert = vec![false; events.len()];
    let mut inserted = 0;
    let mut last_is_space = false;
    for (i, event) in events.iter().enumerate() {
        if dead[i] {
            continue;
        }
        match event {
            RenderEvent::Space => last_is_space = true,
            RenderEvent::Close { .. } => {
                if !last_is_space && !next_is_space[i + 1] {
                    if let Some(open) = partner[i] {
                        if wants_space(rules, &events, &partner, markers, absent, open, i) {
                            insert[i] = true;
                            inserted += 1;
                            last_is_space = true;
                        }
                    }
                }
            }
            _ => {
                if let Some(c) = printed_text(event).and_then(|t| t.chars().next_back()) {
                    last_is_space = c.is_whitespace();
                }
            }
        }
    }

    let mut out = Vec::with_capacity(events.len() + inserted);
    for (event, space_after) in events.into_iter().zip(insert) {
        out.push(event);
        if space_after {
            out.push(RenderEvent::Space);
        }
    }
    out
}

/// The printed text of `events` with each whitespace run one space and none
/// at either end. A [`RenderEvent::Space`] counts as whitespace.
pub fn events_to_text(events: &[RenderEvent]) -> String {
    let mut out = Collapsed::new(usize::MAX);
    for event in events {
        match event {
            RenderEvent::Space => out.space(),
            _ => {
                if let Some(text) = printed_text(event) {
                    out.push(text);
                }
            }
        }
    }
    out.into_text()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(after: &str) -> WhitespaceRule {
        WhitespaceRule {
            after: after.to_string(),
            unless_own_text: None,
            unless_next: Vec::new(),
            look_past: Vec::new(),
        }
    }

    #[test]
    fn serde_round_trip() {
        let json = r#"[{"after":"tei-w","unless_own_text":"^[»(\\[]+$","unless_next":[{"selector":"tei-w","text":"^[.,;:!?]+$"},{"selector":"tei-ptr"}],"look_past":["anchor","ptr"]}]"#;
        let rules: Vec<WhitespaceRule> = serde_json::from_str(json).unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].look_past, vec!["anchor", "ptr"]);
        let back = serde_json::to_string(&rules).unwrap();
        assert_eq!(back, json);
        assert_eq!(serde_json::from_str::<Vec<WhitespaceRule>>(&back).unwrap(), rules);
    }

    #[test]
    fn normalize_cleans_fields() {
        let mut r = rule("  tei-w ");
        r.unless_own_text = Some("  ".into());
        r.unless_next = vec![UnlessNext { selector: Some(" ".into()), text: Some("".into()) }];
        r.look_past = vec![" Anchor ".into(), "".into(), "  ".into(), "PTR".into()];
        let out = normalize(vec![r]).unwrap();
        assert_eq!(out[0].after, "tei-w");
        assert_eq!(out[0].unless_own_text, None);
        assert!(out[0].unless_next.is_empty());
        assert_eq!(out[0].look_past, vec!["anchor", "ptr"]);
    }

    #[test]
    fn normalize_keeps_partial_unless_next() {
        let mut r = rule("tei-w");
        r.unless_next = vec![
            UnlessNext { selector: Some(" tei-w ".into()), text: Some("".into()) },
            UnlessNext { selector: None, text: None },
        ];
        let out = normalize(vec![r]).unwrap();
        assert_eq!(out[0].unless_next.len(), 1);
        let u = &out[0].unless_next[0];
        assert_eq!(u.selector.as_deref(), Some("tei-w"));
        assert_eq!(u.text, None);
    }

    #[test]
    fn normalize_rejects_empty_after() {
        let err = normalize(vec![rule("tei-w"), rule("  ")]).unwrap_err();
        assert_eq!(err.index, 1);
    }

    #[test]
    fn compile_rejects_bad_selector() {
        assert_eq!(compile(&normalize(vec![rule("w")]).unwrap()).unwrap_err().index, 0);
        let mut r = rule("tei-w");
        r.unless_next = vec![
            UnlessNext { selector: Some("tei-w".into()), text: None },
            UnlessNext { selector: Some("nope".into()), text: None },
        ];
        let err = compile(&normalize(vec![r]).unwrap()).unwrap_err();
        assert!(err.to_string().contains("unless_next[1].selector"));
    }

    #[test]
    fn compile_rejects_bad_regex() {
        let mut r = rule("tei-w");
        r.unless_own_text = Some("(".into());
        assert!(compile(&normalize(vec![r]).unwrap()).is_err());
        let mut r = rule("tei-w");
        r.unless_next = vec![UnlessNext { selector: None, text: Some("[".into()) }];
        let err = compile(&normalize(vec![r]).unwrap()).unwrap_err();
        assert!(err.to_string().contains("unless_next[0].text"));
    }

    #[test]
    fn normalize_rejects_tei_prefixed_look_past() {
        let mut r = rule("tei-w");
        r.look_past = vec!["tei-anchor".into()];
        let err = normalize(vec![r]).unwrap_err();
        assert!(err.to_string().contains("tei-anchor"));
    }

    #[test]
    fn compile_counts_rules() {
        let compiled = compile(&[rule("tei-w"), rule("tei-pc")]).unwrap();
        assert_eq!(compiled.rules().len(), 2);
        assert!(!compiled.is_empty());
    }

    #[test]
    fn empty_is_empty() {
        assert!(compile(&[]).unwrap().is_empty());
        assert!(WhitespaceRules::default().is_empty());
        assert!(normalize(Vec::new()).unwrap().is_empty());
    }

    /// Build events from a mini notation: `<w>`, `</w>`, `<w/>`, `<anchor key=value/>`,
    /// `{label}` and plain text. Node ids count up from 1 in document order.
    fn events(src: &str) -> Vec<RenderEvent> {
        let mut out = Vec::new();
        let mut next_id = 1;
        let mut rest = src;
        while !rest.is_empty() {
            if let Some(tail) = rest.strip_prefix('<') {
                let (tag, tail) = tail.split_once('>').unwrap();
                rest = tail;
                let close = |name: &str| RenderEvent::Close { name: name.to_string(), namespace: None };
                if let Some(name) = tag.strip_prefix('/') {
                    out.push(close(name));
                    continue;
                }
                let mut words = tag.trim_end_matches('/').split_whitespace();
                let name = words.next().unwrap();
                let attrs = words
                    .map(|w| {
                        let (key, value) = w.split_once('=').unwrap();
                        (key.to_string(), value.to_string())
                    })
                    .collect();
                out.push(RenderEvent::Open {
                    node_id: NodeId(next_id),
                    name: name.to_string(),
                    namespace: None,
                    xml_id: None,
                    durable_id: None,
                    datei_attrs: vec![],
                    attrs,
                });
                next_id += 1;
                if tag.ends_with('/') {
                    out.push(close(name));
                }
            } else if let Some(tail) = rest.strip_prefix('{') {
                let (text, tail) = tail.split_once('}').unwrap();
                out.push(RenderEvent::LabelInsert { text: text.to_string() });
                rest = tail;
            } else {
                let end = rest.find(['<', '{']).unwrap_or(rest.len());
                out.push(RenderEvent::Text { node_id: NodeId(0), text: rest[..end].to_string() });
                rest = &rest[end..];
            }
        }
        out
    }

    /// Render events in the notation of [`events`], with `~` for a `Space`.
    fn show(events: &[RenderEvent]) -> String {
        events
            .iter()
            .map(|e| match e {
                RenderEvent::Open { name, .. } => format!("<{name}>"),
                RenderEvent::Close { name, .. } => format!("</{name}>"),
                RenderEvent::Text { text, .. } => text.clone(),
                RenderEvent::LabelInsert { text } => format!("{{{text}}}"),
                RenderEvent::IiifImages { .. } => "[images]".to_string(),
                RenderEvent::Space => "~".to_string(),
            })
            .collect()
    }

    fn apply_with(src: &str, rules: Vec<WhitespaceRule>, markers: &HashMap<NodeId, Vec<String>>) -> String {
        let compiled = compile(&rules).unwrap();
        show(&apply_whitespace_rules(events(src), &compiled, markers, &HashSet::new()))
    }

    fn apply(src: &str, rules: Vec<WhitespaceRule>) -> String {
        apply_with(src, rules, &HashMap::new())
    }

    fn unless_next(selector: Option<&str>, text: Option<&str>) -> Vec<UnlessNext> {
        vec![UnlessNext {
            selector: selector.map(String::from),
            text: text.map(String::from),
        }]
    }

    fn w_before_pc() -> WhitespaceRule {
        WhitespaceRule {
            unless_next: unless_next(Some("tei-pc"), Some(r"^[.,;:!?)\]]")),
            ..rule("tei-w")
        }
    }

    fn w_before_punct_w() -> WhitespaceRule {
        WhitespaceRule {
            unless_next: unless_next(Some("tei-w"), Some("^[.,;:!?]+$")),
            ..rule("tei-w")
        }
    }

    fn own_text_rule(after: &str, pattern: &str) -> WhitespaceRule {
        WhitespaceRule { unless_own_text: Some(pattern.to_string()), ..rule(after) }
    }

    #[test]
    fn space_after_every_adjacent_word() {
        assert_eq!(
            apply("<w>alles</w><w>gesagt.</w>", vec![rule("tei-w")]),
            "<w>alles</w>~<w>gesagt.</w>~"
        );
    }

    #[test]
    fn source_space_gets_no_second_space() {
        assert_eq!(apply("<w>a</w> <w>b</w>", vec![rule("tei-w")]), "<w>a</w> <w>b</w>~");
    }

    #[test]
    fn pc_rule_suppresses_space_before_punctuation() {
        assert_eq!(
            apply("<w>alles</w><w>gesagt</w><pc>.</pc>", vec![w_before_pc()]),
            "<w>alles</w>~<w>gesagt</w><pc>.</pc>"
        );
    }

    #[test]
    fn opening_and_closing_pc_rules() {
        let rules = vec![w_before_pc(), own_text_rule("tei-pc", r"^[(\[]$")];
        assert_eq!(
            apply("<w>alles</w><pc>(</pc><w>so</w><pc>)</pc>", rules),
            "<w>alles</w>~<pc>(</pc><w>so</w><pc>)</pc>~"
        );
    }

    #[test]
    fn punctuation_only_w_suppresses_space() {
        assert_eq!(
            apply("<w>gesagt</w><w>.</w>", vec![w_before_punct_w()]),
            "<w>gesagt</w><w>.</w>~"
        );
    }

    #[test]
    fn plain_text_next_with_text_regex_suppresses() {
        let r = WhitespaceRule {
            unless_next: unless_next(None, Some("^[.,;:!?]")),
            ..rule("tei-w")
        };
        assert_eq!(
            apply("<p><w>gesagt</w>. <w>Ja</w></p>", vec![r]),
            "<p><w>gesagt</w>. <w>Ja</w>~</p>"
        );
    }

    #[test]
    fn plain_text_next_never_matches_a_selector() {
        let r = WhitespaceRule {
            unless_next: unless_next(Some("tei-pc"), None),
            ..rule("tei-w")
        };
        assert_eq!(
            apply("<p><w>gesagt</w>. <w>Ja</w></p>", vec![r]),
            "<p><w>gesagt</w>~. <w>Ja</w>~</p>"
        );
    }

    fn cond(selector: Option<&str>, text: Option<&str>) -> UnlessNext {
        UnlessNext {
            selector: selector.map(String::from),
            text: text.map(String::from),
        }
    }

    fn any_of(conditions: Vec<UnlessNext>) -> WhitespaceRule {
        WhitespaceRule { unless_next: conditions, ..rule("tei-w") }
    }

    #[test]
    fn any_condition_suppresses() {
        let r = any_of(vec![
            cond(Some("tei-pc"), Some("^[.,]$")),
            cond(Some("tei-lb"), None),
            cond(None, Some("^;")),
        ]);
        assert_eq!(apply("<p><w>a</w><pc>.</pc></p>", vec![r.clone()]), "<p><w>a</w><pc>.</pc></p>");
        assert_eq!(apply("<p><w>a</w><lb/></p>", vec![r.clone()]), "<p><w>a</w><lb></lb></p>");
        assert_eq!(apply("<p><w>a</w>;b</p>", vec![r.clone()]), "<p><w>a</w>;b</p>");
    }

    #[test]
    fn no_condition_holding_gives_space() {
        let r = any_of(vec![
            cond(Some("tei-pc"), Some("^[.,]$")),
            cond(Some("tei-lb"), None),
            cond(None, Some("^;")),
        ]);
        assert_eq!(
            apply("<p><w>a</w><pc>!</pc></p>", vec![r.clone()]),
            "<p><w>a</w>~<pc>!</pc></p>"
        );
        assert_eq!(
            apply("<p><w>a</w><hi>x</hi></p>", vec![r.clone()]),
            "<p><w>a</w>~<hi>x</hi></p>"
        );
        assert_eq!(apply("<p><w>a</w>b</p>", vec![r]), "<p><w>a</w>~b</p>");
    }

    #[test]
    fn empty_condition_list_never_suppresses() {
        assert_eq!(apply("<w>a</w><pc>.</pc>", vec![any_of(Vec::new())]), "<w>a</w>~<pc>.</pc>");
    }

    #[test]
    fn conditions_share_the_rule_look_past() {
        let r = WhitespaceRule {
            look_past: vec!["anchor".into()],
            ..any_of(vec![cond(Some("tei-pc"), None), cond(Some("tei-lb"), None)])
        };
        assert_eq!(
            apply("<p><w>a</w><anchor/><lb/></p>", vec![r.clone()]),
            "<p><w>a</w><anchor></anchor><lb></lb></p>"
        );
        assert_eq!(
            apply("<p><w>a</w><anchor/><pc>.</pc></p>", vec![r]),
            "<p><w>a</w><anchor></anchor><pc>.</pc></p>"
        );
    }

    #[test]
    fn markers_before_a_word_suppress_the_space() {
        let r = any_of(vec![
            cond(Some("tei-w"), Some("^[.,;:!?]+$")),
            cond(Some("tei-ptr"), None),
            cond(Some(r#"tei-anchor[data-type="variant"]"#), None),
        ]);
        assert_eq!(
            apply("<w>x</w><ptr/><anchor data-type=variant/><w>y</w>", vec![r]),
            "<w>x</w><ptr></ptr><anchor></anchor><w>y</w>~"
        );
    }

    #[test]
    fn own_text_suppresses() {
        assert_eq!(
            apply("<w>»</w><w>Wort</w>", vec![own_text_rule("tei-w", r"^[»(\[]+$")]),
            "<w>»</w><w>Wort</w>~"
        );
    }

    #[test]
    fn test_own_text_skips_an_absent_descendant() {
        let compiled = compile(&[own_text_rule("tei-w", "^»$")]).unwrap();
        let src = "<w>»<del>x</del></w><w>Wort</w>";
        let absent = HashSet::from([NodeId(2)]);
        let out = show(&apply_whitespace_rules(events(src), &compiled, &HashMap::new(), &absent));
        assert_eq!(out, "<w>»<del>x</del></w><w>Wort</w>~");
        let out = show(&apply_whitespace_rules(
            events(src),
            &compiled,
            &HashMap::new(),
            &HashSet::new(),
        ));
        assert_eq!(out, "<w>»<del>x</del></w>~<w>Wort</w>~");
    }

    #[test]
    fn own_text_spans_nested_elements() {
        assert_eq!(
            apply("<w>ge<hi>sagt</hi>.</w><w>Ja</w>", vec![own_text_rule("tei-w", r"sagt\.$")]),
            "<w>ge<hi>sagt</hi>.</w><w>Ja</w>~"
        );
    }

    #[test]
    fn look_past_skips_anchor_subtrees() {
        let src = "<w>gesagt</w><anchor/><w>.</w>";
        let with = WhitespaceRule { look_past: vec!["anchor".into()], ..w_before_punct_w() };
        assert_eq!(apply(src, vec![with]), "<w>gesagt</w><anchor></anchor><w>.</w>~");
        assert_eq!(apply(src, vec![w_before_punct_w()]), "<w>gesagt</w>~<anchor></anchor><w>.</w>~");
    }

    #[test]
    fn only_look_past_elements_until_parent_close_gives_space() {
        let r = WhitespaceRule {
            unless_next: unless_next(Some("tei-w"), None),
            look_past: vec!["anchor".into()],
            ..rule("tei-w")
        };
        assert_eq!(
            apply("<p><w>a</w><anchor/><anchor/></p>", vec![r]),
            "<p><w>a</w>~<anchor></anchor><anchor></anchor></p>"
        );
    }

    #[test]
    fn lb_between_words() {
        let w = WhitespaceRule {
            unless_next: unless_next(Some("tei-lb"), None),
            ..rule("tei-w")
        };
        let src = "<w>foo</w><lb/><w>bar</w>";
        assert_eq!(apply(src, vec![w.clone()]), "<w>foo</w><lb></lb><w>bar</w>~");
        assert_eq!(apply(src, vec![w, rule("tei-lb")]), "<w>foo</w><lb></lb>~<w>bar</w>~");
    }

    #[test]
    fn last_child_spaces_inside_parent() {
        assert_eq!(
            apply("<hi><w>x</w></hi><w>y</w>", vec![rule("tei-w")]),
            "<hi><w>x</w>~</hi><w>y</w>~"
        );
    }

    #[test]
    fn alternatives_are_spaced_each() {
        assert_eq!(
            apply(
                "<choice><abbr><w>a</w></abbr><expan><w>b</w></expan></choice>",
                vec![rule("tei-w")]
            ),
            "<choice><abbr><w>a</w>~</abbr><expan><w>b</w>~</expan></choice>"
        );
    }

    #[test]
    fn label_insert_counts_as_printed_and_own_text() {
        assert_eq!(apply("<w>a{ }</w><w>b</w>", vec![rule("tei-w")]), "<w>a{ }</w><w>b</w>~");
        assert_eq!(apply("<w>{»}</w><w>b</w>", vec![rule("tei-w")]), "<w>{»}</w>~<w>b</w>~");
        assert_eq!(
            apply("<w>{»}</w><w>b</w>", vec![own_text_rule("tei-w", "^»$")]),
            "<w>{»}</w><w>b</w>~"
        );
    }

    #[test]
    fn several_matching_rules_give_one_space() {
        assert_eq!(
            apply("<w>a</w><w>b</w>", vec![own_text_rule("tei-w", "^a$"), rule("tei-w")]),
            "<w>a</w>~<w>b</w>~"
        );
        assert_eq!(
            apply("<w>a</w><w>b</w>", vec![rule("tei-w"), rule("tei-w")]),
            "<w>a</w>~<w>b</w>~"
        );
    }

    #[test]
    fn marker_selector_matches_only_marked_elements() {
        let markers = HashMap::from([(NodeId(2), vec!["datei-no-rend".to_string()])]);
        assert_eq!(
            apply_with("<w>a</w><w>b</w>", vec![rule("tei-w.datei-no-rend")], &markers),
            "<w>a</w><w>b</w>~"
        );
    }

    #[test]
    fn regex_anchoring() {
        let src = "<w>xay</w><w>b</w>";
        assert_eq!(apply(src, vec![own_text_rule("tei-w", "a")]), "<w>xay</w><w>b</w>~");
        assert_eq!(apply(src, vec![own_text_rule("tei-w", "^a$")]), "<w>xay</w>~<w>b</w>~");
    }

    /// Keller-shaped: a word is followed by a space unless a punctuation
    /// word, a pointer or a variant anchor comes next; `lb` and `anchor` are
    /// looked past.
    fn keller_word_rule() -> WhitespaceRule {
        WhitespaceRule {
            unless_next: vec![
                UnlessNext {
                    selector: Some("tei-w".into()),
                    text: Some("^[.,;:!?]+$".into()),
                },
                UnlessNext { selector: Some("tei-ptr".into()), text: None },
                UnlessNext {
                    selector: Some(r#"tei-anchor[data-type="variant"]"#.into()),
                    text: None,
                },
            ],
            look_past: vec!["lb".into(), "anchor".into()],
            ..rule("tei-w")
        }
    }

    /// `w`, `lb`, `anchor`, an empty `w` (node 4), then `w ","`.
    const SPLIT_WORD: &str = "<w>Naturwissenschaften</w><lb/><anchor/><w/><w>,</w>";

    #[test]
    fn an_element_the_substitution_emptied_is_looked_past() {
        let compiled = compile(&[keller_word_rule()]).unwrap();
        let absent = HashSet::from([NodeId(4)]);
        let out = show(&apply_whitespace_rules(events(SPLIT_WORD), &compiled, &HashMap::new(), &absent));
        assert_eq!(out, "<w>Naturwissenschaften</w><lb></lb><anchor></anchor><w></w><w>,</w>~");
    }

    #[test]
    fn test_emptied_word_between_words_keeps_the_space_after_the_first() {
        let compiled = compile(&[keller_word_rule()]).unwrap();
        let out = show(&apply_whitespace_rules(
            events("<w>a</w><w/><w>b</w>"),
            &compiled,
            &HashMap::new(),
            &HashSet::from([NodeId(2)]),
        ));
        assert_eq!(out, "<w>a</w>~<w></w><w>b</w>~");
    }

    #[test]
    fn test_absent_element_text_does_not_hide_the_next_word_from_the_rule() {
        let compiled = compile(&[rule("tei-w")]).unwrap();
        let src = "<w>a</w><del> x</del><w>b</w>";
        let absent = HashSet::from([NodeId(2)]);
        let out = show(&apply_whitespace_rules(events(src), &compiled, &HashMap::new(), &absent));
        assert_eq!(out, "<w>a</w>~<del> x</del><w>b</w>~");
    }

    #[test]
    fn test_absent_element_gets_no_rule_space_after_its_close() {
        let compiled = compile(&[rule("tei-w")]).unwrap();
        let absent = HashSet::from([NodeId(2)]);
        let out = show(&apply_whitespace_rules(
            events("<w>a</w><w>x</w>"),
            &compiled,
            &HashMap::new(),
            &absent,
        ));
        assert_eq!(out, "<w>a</w>~<w>x</w>");
    }

    #[test]
    fn a_source_empty_element_keeps_the_space_before_it() {
        assert_eq!(
            apply(SPLIT_WORD, vec![keller_word_rule()]),
            "<w>Naturwissenschaften</w>~<lb></lb><anchor></anchor><w></w><w>,</w>~"
        );
    }

    #[test]
    fn no_rules_leaves_stream_unchanged() {
        let src = events("<w>a</w><w>b</w>");
        let out = apply_whitespace_rules(src.clone(), &WhitespaceRules::default(), &HashMap::new(), &HashSet::new());
        assert_eq!(out, src);
    }

    #[test]
    fn events_to_text_collapses_and_trims() {
        let mut src = events("<w> a\n </w><w>b{ c}</w>");
        src.insert(2, RenderEvent::Space);
        assert_eq!(events_to_text(&src), "a b c");
    }
}
