//! The field tables: which they are, and that `fields_index::clear` empties
//! every one.

use datei_store_build::ir::writes::*;
use datei_store_build::ir::{fields_index, IrDb, IrError};
use rusqlite::Connection;
use tempfile::TempDir;

const TABLES: [&str; 3] = ["field_values", "field_meta", "field_inputs"];

fn open() -> (TempDir, IrDb) {
    let dir = TempDir::new().expect("tempdir");
    let db = IrDb::open(&dir.path().join(".tei-ir.sqlite")).expect("open");
    (dir, db)
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .expect(table)
}

/// Every `field_*` table is one `clear` empties.
#[test]
fn every_field_table_is_cleared_by_clear() {
    let (_dir, mut db) = open();
    db.with_lifecycle_tx(|tx| {
        let c = tx.conn();
        let mut stmt = c.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' \
             AND name LIKE 'field\\_%' ESCAPE '\\' ORDER BY name",
        )?;
        let tables: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let mut expected = TABLES.map(String::from).to_vec();
        expected.sort();
        assert_eq!(tables, expected);

        c.execute_batch(
            "INSERT INTO field_values VALUES (1, 1, 'date', 0, '1849', 0.0, 1.0);
             INSERT INTO field_meta VALUES (1, 'ab', 't');
             INSERT INTO field_inputs VALUES ('engine', 'ab');",
        )?;
        for table in TABLES {
            assert_eq!(count(c, table), 1, "{table}");
        }
        fields_index::clear(c)?;
        for table in TABLES {
            assert_eq!(count(c, table), 0, "{table}");
        }
        Ok::<_, IrError>(())
    })
    .expect("tx");
}
