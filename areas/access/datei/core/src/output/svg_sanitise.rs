//! Allow-list sanitiser for a project's logo SVG.
//!
//! Only the elements in `ALLOWED_ELEMENTS` survive; any other element goes
//! with its whole subtree. Attributes that can run script or fetch an
//! external resource are dropped.

use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::Writer;
use roxmltree::{Document, Node};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// The CSS functions that load a resource from a string, or from an
/// attribute's value, as well as from a `url()`: refused in a logo's
/// attributes, and in a chrome theme's CSS (`chrome_theme`).
pub const LOADING_FUNCTIONS: &[&str] = &["image-set(", "image(", "cross-fade(", "src(", "element(", "attr("];

const ALLOWED_ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "defs",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "title",
    "desc",
    "use",
];

/// A sanitised logo.
pub struct Sanitised {
    pub svg: String,
    /// What was removed, in document order, each named for the operator's
    /// report (e.g. "element script", "attribute onclick on rect").
    pub removed: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum SvgError {
    #[error("the logo is not well-formed XML: {0}")]
    Xml(String),
    #[error("the logo's root is not an SVG <svg> element")]
    NotSvg,
}

/// Parses `svg`, drops everything outside the allow-list and returns the
/// remaining document with the list of removals.
pub fn sanitise(svg: &str) -> Result<Sanitised, SvgError> {
    let doc = Document::parse(svg).map_err(|e| SvgError::Xml(e.to_string()))?;
    let root = doc.root_element();
    if root.tag_name().namespace() != Some(SVG_NS) || root.tag_name().name() != "svg" {
        return Err(SvgError::NotSvg);
    }
    let mut writer = Writer::new(Vec::new());
    let mut removed = Vec::new();
    write_element(&mut writer, root, true, &mut removed);
    let svg = String::from_utf8(writer.into_inner()).expect("the writer writes UTF-8");
    Ok(Sanitised { svg, removed })
}

fn write_element(writer: &mut Writer<Vec<u8>>, node: Node, is_root: bool, removed: &mut Vec<String>) {
    let name = node.tag_name().name();
    let mut start = BytesStart::new(name);
    if is_root {
        start.push_attribute(("xmlns", SVG_NS));
    }
    let mut kept = Vec::new();
    for attr in node.attributes() {
        let qualified = match attr.namespace() {
            None => attr.name().to_string(),
            Some(XLINK_NS) => format!("xlink:{}", attr.name()),
            Some(XML_NS) if attr.name() != "base" => format!("xml:{}", attr.name()),
            Some(_) => {
                removed.push(format!("attribute {} on {name}", attr.name()));
                continue;
            }
        };
        if attribute_is_unsafe(attr.name(), attr.value()) {
            removed.push(format!("attribute {qualified} on {name}"));
            continue;
        }
        kept.push((qualified, attr.value()));
    }
    if kept.iter().any(|(q, _)| q.starts_with("xlink:")) {
        start.push_attribute(("xmlns:xlink", XLINK_NS));
    }
    for (qualified, value) in &kept {
        start.push_attribute((qualified.as_str(), *value));
    }
    emit(writer, Event::Start(start));
    for child in node.children() {
        if child.is_element() {
            let tag = child.tag_name();
            if tag.namespace() == Some(SVG_NS) && ALLOWED_ELEMENTS.contains(&tag.name()) {
                write_element(writer, child, false, removed);
            } else {
                removed.push(format!("element {}", tag.name()));
            }
        } else if child.is_text() {
            emit(writer, Event::Text(BytesText::new(child.text().unwrap_or_default())));
        }
    }
    emit(writer, Event::End(BytesEnd::new(name)));
}

fn emit(writer: &mut Writer<Vec<u8>>, event: Event) {
    writer.write_event(event).expect("writing to a Vec cannot fail");
}

/// `local` is the attribute's name without any prefix.
fn attribute_is_unsafe(local: &str, value: &str) -> bool {
    let lower = local.to_ascii_lowercase();
    if lower.starts_with("on") {
        return true;
    }
    if lower == "href" && !value.starts_with('#') {
        return true;
    }
    // A CSS escape can spell `url(` past the check below, in `style` and in every presentation
    // attribute (`fill`, `filter`, `mask`, ...), which browsers parse as CSS too.
    if value.contains('\\') {
        return true;
    }
    has_external_url(value)
}

/// True when any `url(` in `value` is not a fragment reference `url(#…)`,
/// or `value` calls a CSS function that loads a resource from a string.
fn has_external_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if LOADING_FUNCTIONS.iter().any(|f| lower.contains(f)) {
        return true;
    }
    lower
        .match_indices("url(")
        .any(|(i, _)| !lower[i + 4..].trim_start().starts_with('#'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(inner: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10">{inner}</svg>"#
        )
    }

    fn element_names(svg: &str) -> Vec<String> {
        let doc = Document::parse(svg).expect("output parses");
        doc.descendants()
            .filter(|n| n.is_element())
            .map(|n| n.tag_name().name().to_string())
            .collect()
    }

    fn assert_removed(inner: &str, gone: &str, reported: &str) {
        let out = sanitise(&wrap(inner)).unwrap();
        assert!(!out.svg.contains(gone), "{gone} still in {}", out.svg);
        assert_eq!(out.removed, vec![reported.to_string()]);
        Document::parse(&out.svg).expect("output parses");
    }

    #[test]
    fn removes_a_style_with_a_loading_function() {
        assert_removed(
            r#"<rect style="mask-image:image-set('https://e.example/a.png' 1x)"/>"#,
            "e.example",
            "attribute style on rect",
        );
    }

    #[test]
    fn removes_an_escaped_presentation_attribute() {
        assert_removed(
            r#"<rect fill="u\72l(https://e.example/x)"/>"#,
            "e.example",
            "attribute fill on rect",
        );
    }

    #[test]
    fn removes_an_escaped_style_and_xml_base() {
        let out = sanitise(&wrap(
            r#"<rect style="fill:u\72l(https://e.example/x)" xml:base="https://e.example/"/>"#,
        ))
        .unwrap();
        assert!(!out.svg.contains("e.example"), "{}", out.svg);
        assert_eq!(
            out.removed,
            vec![
                "attribute style on rect".to_string(),
                "attribute base on rect".to_string()
            ]
        );
    }

    #[test]
    fn removes_script() {
        assert_removed("<script>alert(1)</script><g/>", "script", "element script");
    }

    #[test]
    fn removes_foreign_object_with_subtree() {
        assert_removed(
            "<foreignObject><div>x</div></foreignObject>",
            "foreignObject",
            "element foreignObject",
        );
    }

    #[test]
    fn removes_image() {
        assert_removed(r#"<image href="a.png"/>"#, "image", "element image");
    }

    #[test]
    fn removes_style_element() {
        assert_removed("<style>*{fill:red}</style>", "style", "element style");
    }

    #[test]
    fn removes_animate() {
        assert_removed(r#"<animate attributeName="x"/>"#, "animate", "element animate");
    }

    #[test]
    fn removes_set() {
        assert_removed(r#"<set attributeName="x"/>"#, "<set", "element set");
    }

    #[test]
    fn removes_foreign_namespace_element() {
        assert_removed(r#"<x:a xmlns:x="urn:x"/>"#, "x:a", "element a");
    }

    #[test]
    fn removes_onclick() {
        assert_removed(r#"<rect onclick="alert(1)"/>"#, "onclick", "attribute onclick on rect");
    }

    #[test]
    fn removes_external_href_on_use() {
        assert_removed(
            r#"<use href="https://e.example/a.svg#x"/>"#,
            "e.example",
            "attribute href on use",
        );
    }

    #[test]
    fn removes_external_xlink_href() {
        assert_removed(
            r#"<use xlink:href="https://e.example/a.svg#x"/>"#,
            "e.example",
            "attribute xlink:href on use",
        );
    }

    #[test]
    fn removes_style_attribute_with_external_url() {
        assert_removed(
            r#"<rect style="fill:url(http://e.example/x)"/>"#,
            "e.example",
            "attribute style on rect",
        );
    }

    #[test]
    fn removes_fill_with_external_url() {
        assert_removed(
            r#"<rect fill="url(https://e.example/x)"/>"#,
            "e.example",
            "attribute fill on rect",
        );
    }

    #[test]
    fn removes_external_url_after_a_local_one() {
        assert_removed(
            r##"<rect style="fill:url(#a);stroke:url(http://e.example/x)"/>"##,
            "e.example",
            "attribute style on rect",
        );
    }

    #[test]
    fn keeps_local_url_and_local_use() {
        let inner = r##"<defs><linearGradient id="grad"><stop offset="0"/></linearGradient><path id="a" d="M0 0"/></defs><rect fill="url(#grad)"/><use href="#a"/>"##;
        let out = sanitise(&wrap(inner)).unwrap();
        assert!(out.removed.is_empty());
        assert!(out.svg.contains(r##"fill="url(#grad)""##));
        assert!(out.svg.contains(r##"href="#a""##));
    }

    #[test]
    fn clean_logo_round_trips() {
        let inner = r##"<title>Logo &amp; mark</title><g id="g"><path d="M0 0L10 10"/><text xml:space="preserve">a &lt; b</text><use xlink:href="#g"/></g>"##;
        let out = sanitise(&wrap(inner)).unwrap();
        assert!(out.removed.is_empty());
        assert_eq!(element_names(&out.svg), ["svg", "title", "g", "path", "text", "use"]);
        assert!(out.svg.contains(r#"xmlns:xlink="http://www.w3.org/1999/xlink""#));
        assert!(out.svg.contains(r#"xml:space="preserve""#));
        assert!(out.svg.contains("Logo &amp; mark"));
        assert!(out.svg.contains("a &lt; b"));
    }

    #[test]
    fn comments_and_processing_instructions_are_dropped_silently() {
        let out = sanitise(&wrap("<!-- c --><?pi x?><g/>")).unwrap();
        assert!(out.removed.is_empty());
        assert!(!out.svg.contains("<!--") && !out.svg.contains("<?"));
    }

    #[test]
    fn non_svg_root_is_refused() {
        assert!(matches!(sanitise("<html><body/></html>"), Err(SvgError::NotSvg)));
    }

    #[test]
    fn svg_outside_the_svg_namespace_is_refused() {
        assert!(matches!(sanitise("<svg/>"), Err(SvgError::NotSvg)));
    }

    #[test]
    fn broken_xml_is_refused() {
        assert!(matches!(sanitise("<svg><g></svg>"), Err(SvgError::Xml(_))));
    }

    #[test]
    fn doctype_is_refused() {
        let doc = r#"<!DOCTYPE svg [<!ENTITY a "b">]><svg xmlns="http://www.w3.org/2000/svg"/>"#;
        assert!(matches!(sanitise(doc), Err(SvgError::Xml(_))));
    }
}
