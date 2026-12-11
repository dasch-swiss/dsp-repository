//! The rows of a prepared navigation table, and the markers a page fills in them.

use crate::processing::dom_generator_ir::attr_escape;

/// One painted row, before the displayed unit is known.
///
/// Each cell's markup carries [`SUFFIX_MARK`] where a unit link or an entity
/// link into the painted view takes the carried query suffix, [`ROOT_MARK`]
/// where an entity link takes the project's root, [`UNIT_ROUTE_MARK`] where
/// a trigger link takes the reading route of the unit on screen, and
/// [`CLASS_MARK`] and [`ARIA_MARK`] where a link to a unit marks itself
/// current.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedRow {
    /// The row definition's class token.
    pub row_token: String,
    /// The row definition's level; set on every row of a table or on none.
    pub level: Option<i64>,
    /// The firing node's durable id.
    pub durable_id: Option<String>,
    /// The position of the first unit holding the firing's node; `None`
    /// when it lies in no unit or the table paints no unit link.
    pub unit_pos: Option<usize>,
    /// Each painted cell's 1-based number and markup.
    pub cells: Vec<(usize, String)>,
}

/// A table's painted rows, for one unit or for every unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedTable {
    pub name: String,
    /// Whether the table guard passed; a table whose guard fails paints
    /// nothing, not even its container.
    pub guard: bool,
    /// Whether a cell paints a `node` part holding an element a reference
    /// row of the view matches: its link depends on the page, so a page with
    /// reference links cannot take the rows.
    pub reference_bound: bool,
    /// The HTML ids the cells claimed, which a page holding any of them
    /// already cannot take the rows from.
    pub claimed_ids: Vec<String>,
    pub rows: Vec<PreparedRow>,
}

/// Where a unit link's carried query suffix goes in a cell's markup.
pub const SUFFIX_MARK: char = '\u{1}';
/// Where the project's root goes in an entity link's href.
pub const ROOT_MARK: char = '\u{4}';
/// Where a current link's ` class="…"` goes, on the link's wrapper.
pub const CLASS_MARK: char = '\u{2}';
/// Where a current link's ` aria-current="…"` goes, on its anchor.
pub const ARIA_MARK: char = '\u{3}';
/// Where a trigger link's `href` takes the reading route of the unit on
/// screen ([`fill_unit_route`]). The painter writes it as
/// `href="{mark}image=…&amp;viewer=…" data-iv-href="{the image's address}"`.
pub const UNIT_ROUTE_MARK: char = '\u{5}';

/// What separates a trigger's route query from the image's own address.
const IMAGE_HREF_ATTR: &str = "\" data-iv-href=\"";

/// `html` with each [`UNIT_ROUTE_MARK`] filled: with `route`, the unit's
/// reading route with its carried query, ending in `?` or `&` so that the
/// trigger's `image` and `viewer` attach to it; without one, on a surface
/// with no reading route, each trigger links the image's own address, as
/// a link that targets no viewer does.
pub fn fill_unit_route(html: String, route: Option<&str>) -> String {
    if !html.contains(UNIT_ROUTE_MARK) {
        return html;
    }
    if let Some(route) = route {
        return html.replace(UNIT_ROUTE_MARK, &attr_escape(route));
    }
    let mut out = String::with_capacity(html.len());
    let mut rest = html.as_str();
    while let Some(at) = rest.find(UNIT_ROUTE_MARK) {
        out.push_str(&rest[..at]);
        rest = &rest[at + UNIT_ROUTE_MARK.len_utf8()..];
        // Within the link's start tag, `{query}" data-iv-href="{address}"` becomes `{address}"`.
        let tag = &rest[..rest.find('>').unwrap_or(rest.len())];
        if let Some(at) = tag.find(IMAGE_HREF_ATTR) {
            rest = &rest[at + IMAGE_HREF_ATTR.len()..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRIGGER: &str = "<a href=\"\u{5}image=0123456789abcdef&amp;viewer=pane\" \
                           data-iv-href=\"https://iiif.invalid/1\" data-iv-target=\"t\">p</a>";

    #[test]
    fn test_fill_unit_route_with_a_route_escapes_it_before_the_query() {
        assert_eq!(
            fill_unit_route(format!("{TRIGGER}{TRIGGER}"), Some("/p/v/chunk/3?hide=a&")),
            format!("{TRIGGER}{TRIGGER}").replace('\u{5}', "/p/v/chunk/3?hide=a&amp;")
        );
    }

    #[test]
    fn test_fill_unit_route_without_a_route_keeps_markup_past_the_tag() {
        let stray = "<a href=\"\u{5}image=x\">a</a><a href=\"i\" data-iv-href=\"j\">b</a>";
        assert_eq!(
            fill_unit_route(stray.to_string(), None),
            "<a href=\"image=x\">a</a><a href=\"i\" data-iv-href=\"j\">b</a>"
        );
    }

    #[test]
    fn test_fill_unit_route_without_a_route_links_each_image() {
        assert_eq!(
            fill_unit_route(format!("{TRIGGER} {TRIGGER}"), None),
            "<a href=\"https://iiif.invalid/1\" data-iv-target=\"t\">p</a> \
             <a href=\"https://iiif.invalid/1\" data-iv-target=\"t\">p</a>"
        );
    }
}
