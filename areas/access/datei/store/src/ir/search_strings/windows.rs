//! The windows of a `file_driven` view's text: a node lies in every window
//! with a resolved cell whose node's subtree holds it.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{params, Connection};

use crate::ir::error::IrError;
use crate::ir::types::{SourceFileId, ViewId};

/// The window sets of one `file_driven` view, interned across its files,
/// and the text the walk found in no window. One per view: its set ids
/// are the view's.
#[derive(Debug, Default)]
#[allow(clippy::type_complexity)]
pub struct WindowSets {
    ids: HashMap<Vec<String>, i64>,
    sets: Vec<Vec<String>>,
    outside: u64,
    /// The view's cells by file, as `(doc_order, subtree_end, window_id)`
    /// of their nodes; read once, on the first file.
    cells: Option<HashMap<i64, Vec<(i64, i64, String)>>>,
}

impl WindowSets {
    /// The sets with their ids, each the declared `window_id`s of its
    /// windows, sorted.
    pub fn iter(&self) -> impl Iterator<Item = (i64, &[String])> {
        self.sets
            .iter()
            .enumerate()
            .map(|(id, windows)| (id as i64, windows.as_slice()))
    }

    /// Text nodes in scope, holding a character that makes a token, that
    /// lie in no window.
    pub fn outside(&self) -> u64 {
        self.outside
    }

    pub(super) fn note_outside(&mut self) {
        self.outside += 1;
    }

    fn intern(&mut self, windows: Vec<String>) -> i64 {
        if let Some(&id) = self.ids.get(&windows) {
            return id;
        }
        let id = self.sets.len() as i64;
        self.sets.push(windows.clone());
        self.ids.insert(windows, id);
        id
    }
}

/// The window set of every `doc_order` of file `sf`: from each listed
/// `doc_order` until the next, the set id; `None` for no window. Sorted by
/// `doc_order`. Computed by one sweep over the `[doc_order, subtree_end]`
/// intervals of the cells resolved into the file; the intervals may nest
/// and overlap.
pub(super) fn load_file(
    conn: &Connection,
    view: ViewId,
    sf: SourceFileId,
    sets: &mut WindowSets,
) -> Result<Vec<(i64, Option<i64>)>, IrError> {
    if sets.cells.is_none() {
        let mut by_file: HashMap<i64, Vec<(i64, i64, String)>> = HashMap::new();
        let mut stmt = conn.prepare(
            "SELECT n.source_file_id, n.doc_order, n.subtree_end, c.window_id \
             FROM driven_cell c JOIN nodes n ON n.id = c.node_id WHERE c.view_id = ?1",
        )?;
        let mut rows = stmt.query(params![view.0])?;
        while let Some(r) = rows.next()? {
            by_file.entry(r.get(0)?).or_default().push((r.get(1)?, r.get(2)?, r.get(3)?));
        }
        sets.cells = Some(by_file);
    }
    let cells = sets
        .cells
        .as_mut()
        .and_then(|by_file| by_file.remove(&sf.0))
        .unwrap_or_default();

    // (position, opens, window): a cell's window opens at its node and
    // closes after its subtree.
    let mut events: Vec<(i64, bool, String)> = Vec::with_capacity(cells.len() * 2);
    for (start, end, window) in cells {
        events.push((start, true, window.clone()));
        events.push((end + 1, false, window));
    }
    events.sort_unstable_by_key(|e| e.0);

    let mut active: BTreeMap<String, u32> = BTreeMap::new();
    let mut out: Vec<(i64, Option<i64>)> = Vec::new();
    let mut i = 0;
    while i < events.len() {
        let at = events[i].0;
        while i < events.len() && events[i].0 == at {
            let (_, opens, window) = &events[i];
            let count = active.entry(window.clone()).or_default();
            if *opens {
                *count += 1;
            } else {
                *count -= 1;
                if *count == 0 {
                    active.remove(window);
                }
            }
            i += 1;
        }
        let set = (!active.is_empty()).then(|| sets.intern(active.keys().cloned().collect()));
        if out.last().is_none_or(|&(_, last)| last != set) {
            out.push((at, set));
        }
    }
    Ok(out)
}
