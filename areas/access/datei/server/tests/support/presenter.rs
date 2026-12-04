//! The incubator presenter tests' helpers over `datei-server`'s layout: a project's model is
//! `<dir>/<SHORTCODE>.sqlite`, its name comes from the name port, and the router is nested at the
//! base.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use datei_ports::Shortcode;
use datei_server::serve::{build_readonly_state, serve_router, Base, ServeState};
pub use datei_server_testing::shortcode;
use datei_server_testing::Names;
use datei_store_build::ir::db::list_views_with_slug_and_label_in_conn;
use datei_store_build::ir::writes::*;
use datei_store_build::ir::IrDb;
use datei_store_build_testing::support::copy_read_model;
use rusqlite::Connection;

/// The state serving every model in `dir` at `base`, named by `names` (a project without a name
/// shows its Shortcode), none hidden.
pub async fn state(dir: &Path, names: HashMap<Shortcode, String>, base: Base) -> Result<ServeState, String> {
    build_readonly_state(dir, base, &BTreeSet::new(), &Names(names)).await
}

/// DaTEI's router over `state`, nested at its base as a host mounts it.
pub fn mount(state: Arc<ServeState>) -> Router {
    let base = state.base().as_str().to_owned();
    let router = serve_router(state);
    if base.is_empty() {
        router
    } else {
        Router::new().nest(&base, router)
    }
}

/// Replaces the set of published views in `conn` with exactly the views named `views`; a name
/// the project does not have publishes nothing.
fn replace_published_views(conn: &Connection, views: &[&str]) {
    conn.execute("DELETE FROM view_config WHERE key = 'view.published'", [])
        .expect("clear published views");
    for name in views {
        conn.execute(
            "INSERT INTO view_config (view_id, key, value) \
             SELECT id, 'view.published', 'true' FROM views WHERE name = ?1",
            [name],
        )
        .expect("publish view");
    }
}

/// Replaces the published views of the model file `db` with exactly the views named `views`
/// (none when empty). Opens a raw connection: a finished model is a rollback-journal file, which
/// `IrDb::open` (WAL) does not take.
pub fn set_published_views(db: &Path, views: &[&str]) {
    let conn = Connection::open(db).expect("open the model");
    replace_published_views(&conn, views);
}

/// Sets the project's Shortcode and publishes exactly the views named `views` on `db`.
pub fn mark_published(db: &mut IrDb, shortcode: &Shortcode, views: &[&str]) {
    db.with_lifecycle_tx(|tx| {
        IrDb::set_shortcode_in_conn(tx.conn(), shortcode)?;
        replace_published_views(tx.conn(), views);
        Ok(())
    })
    .expect("set shortcode and published views");
}

/// Sets the project's Shortcode and publishes every view on `db`.
pub fn mark_all_published(db: &mut IrDb, shortcode: &Shortcode) {
    let views: Vec<String> = db
        .with_lifecycle_tx(|tx| {
            Ok(list_views_with_slug_and_label_in_conn(tx.conn())?
                .into_iter()
                .map(|(_, name, _)| name)
                .collect())
        })
        .expect("list views");
    let views: Vec<&str> = views.iter().map(String::as_str).collect();
    mark_published(db, shortcode, &views);
}

/// The live (WAL) model in `live` published under `shortcode` with exactly the views named
/// `views` published, snapshotted as `<SHORTCODE>.sqlite` in a new directory, the layout the
/// server reads.
pub fn publish(live: &Path, shortcode: &Shortcode, views: &[&str]) -> tempfile::TempDir {
    publish_with(live, shortcode, |db| mark_published(db, shortcode, views))
}

/// [`publish`] with every view of the live model published.
pub fn publish_all(live: &Path, shortcode: &Shortcode) -> tempfile::TempDir {
    publish_with(live, shortcode, |db| mark_all_published(db, shortcode))
}

fn publish_with(live: &Path, shortcode: &Shortcode, mark: impl FnOnce(&mut IrDb)) -> tempfile::TempDir {
    let live_db = live.join(".tei-ir.sqlite");
    let mut db = IrDb::open(&live_db).expect("open live db");
    mark(&mut db);
    db.close().expect("close live db");
    let dir = tempfile::TempDir::new().expect("tempdir");
    copy_read_model(&live_db, &dir.path().join(format!("{shortcode}.sqlite"))).expect("snapshot");
    dir
}
