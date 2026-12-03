//! The Rebuild against the fake port (ADR-0008): the reproduction fixture rebuilds from empty, the
//! same way every time, and keeps the project's theme as the configuration writes it.

use datei_store_build::ir::IrDb;
use datei_store_build::rebuild::rebuild;
use datei_store_build_testing::fixture;

/// Columns that record when a row was written, not what it holds.
const VOLATILE_COLUMNS: [&str; 6] = [
    "loaded_at",
    "updated_at",
    "created_at",
    "registered",
    "built_at",
    "imported_at",
];

/// `project_meta` keys that record when the model was created.
const VOLATILE_META_KEYS: &str = "'created_at'";

fn rebuilt() -> IrDb {
    let (files, doc) = fixture();
    let mut db = IrDb::open_in_memory().expect("an in-memory read model");
    rebuild(&mut db, &files, &doc, |_| {}).expect("the fixture rebuilds");
    db
}

/// Every row of every table but the full-text index's own, each as one line of quoted values,
/// leaving out [`VOLATILE_COLUMNS`], in a stable order.
fn dump(db: &IrDb) -> Vec<String> {
    let conn = db.conn();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND sql NOT LIKE 'CREATE VIRTUAL%' ORDER BY name")
        .and_then(|mut stmt| stmt.query_map([], |r| r.get(0))?.collect())
        .expect("the table names");
    let mut out = Vec::new();
    for table in tables {
        let columns: Vec<String> = conn
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .and_then(|mut stmt| stmt.query_map([], |r| r.get(0))?.collect())
            .expect("the column names");
        let kept: Vec<String> = columns
            .into_iter()
            .filter(|c| !VOLATILE_COLUMNS.contains(&c.as_str()))
            .map(|c| format!("quote(\"{c}\")"))
            .collect();
        let only = if table == "project_meta" {
            format!(" WHERE key NOT IN ({VOLATILE_META_KEYS})")
        } else {
            String::new()
        };
        let sql = format!("SELECT {} FROM \"{table}\"{only} ORDER BY 1", kept.join(" || '|' || "));
        let rows: Vec<String> = conn
            .prepare(&sql)
            .and_then(|mut stmt| stmt.query_map([], |r| r.get(0))?.collect())
            .expect("the table's rows");
        out.extend(rows.into_iter().map(|row| format!("{table}: {row}")));
    }
    out
}

#[test]
fn the_fixture_rebuilds_from_empty_into_equal_read_models() {
    let first = dump(&rebuilt());
    let second = dump(&rebuilt());
    assert!(
        first.iter().any(|line| line.starts_with("nav_prepared_meta: ")),
        "the navigation step ran"
    );
    assert_eq!(first.len(), second.len());
    for (a, b) in first.iter().zip(&second) {
        assert_eq!(a, b);
    }
}

#[test]
fn the_project_theme_is_stored_as_the_configuration_writes_it() {
    let (_, doc) = fixture();
    let written = doc.project.theme.clone().expect("the fixture configures a theme");
    let db = rebuilt();
    let stored = IrDb::get_theme_toml_in_conn(db.conn())
        .expect("a read")
        .expect("a stored theme");
    let stored: toml::Table = toml::from_str(&stored).expect("the stored theme is TOML");
    assert_eq!(stored, written);
}
