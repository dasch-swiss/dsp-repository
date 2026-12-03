//! Helpers the engine's integration tests share: a page setup that paints the body, the entries a
//! search listing shows, and a view's slug.

use datei_store_build::ir::search_query::{Content, Entry, Listing, ListingResults, Target};
use datei_store_build::ir::{page_setup, IrError, SlotKind, ViewId};
use rusqlite::Connection;

/// Seeds a view's page setup with one full-width grid item bound to a `main` text slot picking
/// the root `<text>` element, from inside a lifecycle transaction. `seed_default` seeds only an
/// empty item.
pub fn seed_default_with_main_text_slot(conn: &Connection, view: ViewId) -> Result<(), IrError> {
    page_setup::seed_default(conn, view)?;
    let item = page_setup::list_grid_items(conn, view)?[0].id;
    let slot = page_setup::create_slot(
        conn,
        view,
        "main",
        SlotKind::Text,
        page_setup::SlotFlags::default(),
        "text",
        None,
    )?;
    page_setup::bind_item_to_slot(conn, item, Some(slot))?;
    Ok(())
}

/// The entries a listing shows.
pub trait Shown {
    /// The entries shown, plain or by group in group order; an entry in two groups twice.
    fn shown(&self) -> Vec<&Entry>;
}

impl Shown for ListingResults {
    fn shown(&self) -> Vec<&Entry> {
        match &self.content {
            Content::Entries(e) => e.items.iter().collect(),
            Content::Groups(groups) => groups.items.iter().flat_map(|g| &g.entries.items).collect(),
        }
    }
}

/// The slug of `view`.
pub fn slug(conn: &Connection, view: ViewId) -> String {
    conn.query_row("SELECT name FROM views WHERE id = ?1", [view.0], |r| r.get(0))
        .expect("slug")
}

/// The listing `listing` shown on its own at entry page `page`, in the view `view` (`None`: the
/// first view where it has an entry).
pub fn target<'a>(view: Option<&'a str>, listing: &'a str, page: Option<u32>) -> Listing<'a> {
    Listing::Target(Target {
        view,
        listing,
        group: None,
        page: page.and_then(std::num::NonZeroU32::new),
        groups_page: None,
    })
}
