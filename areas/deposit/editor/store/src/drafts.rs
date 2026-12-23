//! [`DraftRepository`] against SQLite.

use async_trait::async_trait;
use editor_core::records::DraftRecord;
use editor_core::repository::{DraftRepository, Result};
use rusqlite::{params, Row};
use shared_instant::utc_millis;

use super::mapping::{instant_column, optional_uuid_column, OptionalRow};
use super::Database;

const ENTITY: &str = "draft";

const SELECT: &str = "SELECT shortcode, payload, updated_by, created_at, updated_at FROM drafts";

fn map_row(row: &Row<'_>) -> rusqlite::Result<DraftRecord> {
    Ok(DraftRecord {
        shortcode: row.get(0)?,
        payload: row.get(1)?,
        updated_by: optional_uuid_column(row, 2)?,
        created_at: instant_column(row, 3)?,
        updated_at: instant_column(row, 4)?,
    })
}

#[async_trait]
impl DraftRepository for Database {
    async fn upsert(&self, draft: &DraftRecord) -> Result<()> {
        let draft = draft.clone();
        self.write(move |tx| {
            // `created_at` is kept from the existing row on conflict: it records
            // when the depositor started, and overwriting it on every save would
            // make a draft look newly created each time it was touched.
            tx.execute(
                // Kept in step with the same upsert in `review_rounds`, which
                // has to run on the transaction that ends the round.
                "INSERT INTO drafts (shortcode, payload, updated_by, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (shortcode) DO UPDATE SET payload = ?2, updated_by = ?3, updated_at = ?5",
                params![
                    draft.shortcode,
                    draft.payload,
                    draft.updated_by.map(|id| id.to_string()),
                    utc_millis(draft.created_at),
                    utc_millis(draft.updated_at),
                ],
            )
        })
        .await
        .map_err(|e| e.into_repository_error(ENTITY))?;
        Ok(())
    }

    async fn find(&self, shortcode: &str) -> Result<Option<DraftRecord>> {
        let shortcode = shortcode.to_string();
        Ok(self
            .read(move |conn| {
                conn.query_row(&format!("{SELECT} WHERE shortcode = ?1"), params![shortcode], map_row)
                    .optional_row()
            })
            .await?)
    }

    async fn list(&self) -> Result<Vec<DraftRecord>> {
        Ok(self
            .read(|conn| {
                let mut stmt = conn.prepare(&format!("{SELECT} ORDER BY updated_at DESC, shortcode"))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect()
            })
            .await?)
    }

    async fn delete(&self, shortcode: &str) -> Result<bool> {
        let shortcode = shortcode.to_string();
        let deleted = self
            .write(move |tx| tx.execute("DELETE FROM drafts WHERE shortcode = ?1", params![shortcode]))
            .await?;
        Ok(deleted > 0)
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use uuid::Uuid;

    use super::super::tests::{count, test_db};
    use super::*;

    fn at(hour: u32) -> Timestamp {
        format!("2026-08-21T{hour:02}:00:00Z").parse().unwrap()
    }

    fn draft(shortcode: &str, payload: &str, author: Option<Uuid>, updated: Timestamp) -> DraftRecord {
        DraftRecord {
            shortcode: shortcode.to_string(),
            payload: payload.to_string(),
            updated_by: author,
            created_at: at(10),
            updated_at: updated,
        }
    }

    #[tokio::test]
    async fn test_upsert_then_find_round_trips_every_field() {
        let db = test_db("drafts-round-trip").await;
        let author = Uuid::new_v4();
        let draft = draft("0801", r#"{"name":"work in progress"}"#, Some(author), at(11));
        db.upsert(&draft).await.unwrap();

        assert_eq!(DraftRepository::find(&db, "0801").await.unwrap(), Some(draft));
    }

    #[tokio::test]
    async fn test_an_instant_is_stored_cut_to_the_millisecond_and_a_malformed_one_is_an_error() {
        let db = test_db("drafts-instant-text").await;
        let updated = "2026-08-21T10:00:00.123999Z".parse().unwrap();
        db.upsert(&draft("0801", "{}", None, updated)).await.unwrap();
        let text: String = db
            .read(|conn| conn.query_row("SELECT updated_at FROM drafts", [], |row| row.get(0)))
            .await
            .unwrap();
        assert_eq!(text, "2026-08-21T10:00:00.123Z");
        let read = DraftRepository::find(&db, "0801").await.unwrap().unwrap().updated_at;
        assert_eq!(read, "2026-08-21T10:00:00.123Z".parse().unwrap());

        db.write(|tx| tx.execute("UPDATE drafts SET updated_at = 'soon'", []))
            .await
            .unwrap();
        assert!(DraftRepository::find(&db, "0801").await.is_err());
    }

    #[tokio::test]
    async fn test_upsert_replaces_the_payload_and_keeps_the_original_created_at() {
        // One draft per project, last write wins.
        let db = test_db("drafts-upsert").await;
        let author = Uuid::new_v4();
        db.upsert(&draft("0801", "first", Some(author), at(11))).await.unwrap();

        let mut later = draft("0801", "second", Some(author), at(13));
        later.created_at = at(12); // A caller that does not know the original.
        db.upsert(&later).await.unwrap();

        let found = DraftRepository::find(&db, "0801").await.unwrap().unwrap();
        assert_eq!(found.payload, "second");
        assert_eq!(found.updated_at, at(13));
        assert_eq!(found.created_at, at(10), "the original created_at must survive the update");
        assert_eq!(
            count(&db, "drafts").await,
            1,
            "an upsert must not add a second row for one project"
        );
    }

    #[tokio::test]
    async fn test_payload_is_stored_verbatim() {
        // This layer never interprets the payload, which is a serialized
        // `ProjectDraft`. A byte-exact round trip is what lets the caller parse
        // it without this layer or a migration having to change.
        let db = test_db("drafts-payload").await;
        let payload = "{\"ar\":\"مرحبا\",\"nested\":{\"a\":[1,2,null]},\"quote\":\"he said \\\"hi\\\"\"}";
        db.upsert(&draft("0820", payload, None, at(11))).await.unwrap();

        assert_eq!(DraftRepository::find(&db, "0820").await.unwrap().unwrap().payload, payload);
    }

    #[tokio::test]
    async fn test_list_returns_every_draft_newest_first() {
        // RDU sees all drafts, not only their own projects'.
        let db = test_db("drafts-list").await;
        db.upsert(&draft("0801", "a", None, at(11))).await.unwrap();
        db.upsert(&draft("0803", "b", None, at(13))).await.unwrap();
        db.upsert(&draft("0805", "c", None, at(12))).await.unwrap();

        let shortcodes: Vec<_> = DraftRepository::list(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|d| d.shortcode)
            .collect();
        assert_eq!(shortcodes, vec!["0803".to_string(), "0805".to_string(), "0801".to_string()]);
    }

    #[tokio::test]
    async fn test_delete_reports_whether_there_was_anything_to_delete() {
        let db = test_db("drafts-delete").await;
        db.upsert(&draft("0801", "a", None, at(11))).await.unwrap();

        assert!(DraftRepository::delete(&db, "0801").await.unwrap());
        assert!(!DraftRepository::delete(&db, "0801").await.unwrap());
        assert_eq!(count(&db, "drafts").await, 0);
    }
}
