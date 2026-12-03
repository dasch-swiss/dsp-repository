//! The rows of a prepared navigation table, and the markers a page fills in them.

/// One painted row, before the displayed unit is known.
///
/// Each cell's markup carries [`SUFFIX_MARK`] where a unit link or an entity
/// link into the painted view takes the carried query suffix, [`ROOT_MARK`]
/// where an entity link takes the project's root, and [`CLASS_MARK`] and
/// [`ARIA_MARK`] where a link to a unit marks itself current.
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
