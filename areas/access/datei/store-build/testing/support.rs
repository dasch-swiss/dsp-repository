//! Helpers the engine's integration tests share: a page setup that paints the body, the entries a
//! search listing shows, a view's slug, and a copy of a read model.

use std::path::Path;

use datei_store_build::ir::db::checkpoint_wal;
use datei_store_build::ir::search_query::{Content, Entry, Listing, ListingResults, Target};
use datei_store_build::ir::{page_setup, IrDb, IrError, SlotKind, ViewId};
use datei_store_build::processing::substitution::RealisationRender;
use rusqlite::Connection;

/// Copies the read model at `db_path` to `out_path` with `VACUUM INTO`: one standalone SQLite
/// file holding the whole database, after a WAL checkpoint so it holds every committed write.
/// `out_path` must not exist. `VACUUM INTO` takes a string literal, not a bound parameter, so the
/// path is embedded with its single quotes doubled: an apostrophe in it cannot end the literal.
pub fn copy_read_model(db_path: &Path, out_path: &Path) -> Result<(), IrError> {
    checkpoint_wal(db_path)?;
    let db = IrDb::open(db_path)?;
    let escaped = out_path.display().to_string().replace('\'', "''");
    db.conn().execute_batch(&format!("VACUUM INTO '{escaped}';"))?;
    db.close()
}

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

/// Declares the TEI default declaration, except that the `choice` pairs `orig|reg`, `sic|corr` and
/// `abbr|expan` have both forms found by diplomatic search, so that the forms of each are readings
/// of one variant point. From inside a lifecycle transaction, before the index is built or walked.
pub fn choices_as_readings(conn: &Connection) -> Result<(), IrError> {
    const CHOICES: &str = r#"{"name":"choice-forms","places":[
        {"element":"choice","forms":["orig","reg"]},
        {"element":"choice","forms":["sic","corr"]},
        {"element":"choice","forms":["abbr","expan"]}],
        "search":{"diplomatic":["orig","reg","sic","corr","abbr","expan"]}}"#;
    let mut declaration: Vec<serde_json::Value> = datei_core::processing::realisation::tei_default_declaration()
        .iter()
        .filter(|r| r.places().iter().all(|p| p.element().as_str() != "choice"))
        .map(|r| serde_json::to_value(r).expect("a realisation serialises"))
        .collect();
    declaration.push(serde_json::from_str(CHOICES).expect("the choice declaration parses"));
    conn.execute(
        "INSERT INTO project_meta(key, value) VALUES('realisations_json', ?1) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [serde_json::to_string(&declaration).expect("a declaration serialises")],
    )?;
    Ok(())
}

/// What `view` shows with no toggle held: the project's declaration at the levels its settings
/// select.
pub fn default_render(conn: &Connection, view: ViewId) -> RealisationRender {
    datei_store_build::ir::view_config::resolve_realisation_render(conn, view, &[]).expect("render")
}
