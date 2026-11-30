use crate::error::Result;
use deadpool_sqlite::Pool;
use kadr_core::events::{
    NewPlaybackError, PlaybackDeliveryMode, PlaybackErrorRecord, PlaybackErrorSeverity,
    PlaybackErrorSource, PlaybackErrorStage,
};
use rusqlite::params;

#[derive(Clone)]
pub struct PlaybackErrorRepository {
    pool: Pool,
}

fn map_playback_error_row(row: &rusqlite::Row) -> rusqlite::Result<PlaybackErrorRecord> {
    let severity_str: String = row.get(2)?;
    let source_str: String = row.get(3)?;
    let stage_str: String = row.get(12)?;
    let delivery_str: String = row.get(13)?;

    Ok(PlaybackErrorRecord {
        id: row.get(0)?,
        created_at: row.get(1)?,
        severity: PlaybackErrorSeverity::from_str_opt(&severity_str)
            .unwrap_or(PlaybackErrorSeverity::Error),
        source: PlaybackErrorSource::from_str_opt(&source_str)
            .unwrap_or(PlaybackErrorSource::Server),
        client_name: row.get(4)?,
        driver: row.get(5)?,
        user_id: row.get(6)?,
        username: row.get(7)?,
        media_item_id: row.get(8)?,
        media_title: row.get(9)?,
        session_id: row.get(10)?,
        hls_session_id: row.get(11)?,
        stage: PlaybackErrorStage::from_str_opt(&stage_str).unwrap_or(PlaybackErrorStage::Start),
        delivery_mode: PlaybackDeliveryMode::from_str_opt(&delivery_str)
            .unwrap_or(PlaybackDeliveryMode::Direct),
        position_seconds: row.get(14)?,
        target_seconds: row.get(15)?,
        error_code: row.get(16)?,
        message: row.get(17)?,
        details: row.get(18)?,
    })
}

impl PlaybackErrorRepository {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn insert_and_prune(
        &self,
        entry: &NewPlaybackError,
        max_rows: usize,
    ) -> Result<PlaybackErrorRecord> {
        let entry = entry.clone();
        let cap = max_rows.max(1) as i64;
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO playback_errors (
                    created_at, severity, source, client_name, driver,
                    user_id, username, media_item_id, media_title,
                    session_id, hls_session_id, stage, delivery_mode,
                    position_seconds, target_seconds, error_code, message, details
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5,
                    ?6, ?7, ?8, ?9,
                    ?10, ?11, ?12, ?13,
                    ?14, ?15, ?16, ?17, ?18
                 )",
                params![
                    entry.created_at,
                    entry.severity.as_str(),
                    entry.source.as_str(),
                    entry.client_name,
                    entry.driver,
                    entry.user_id,
                    entry.username,
                    entry.media_item_id,
                    entry.media_title,
                    entry.session_id,
                    entry.hls_session_id,
                    entry.stage.as_str(),
                    entry.delivery_mode.as_str(),
                    entry.position_seconds,
                    entry.target_seconds,
                    entry.error_code,
                    entry.message,
                    entry.details,
                ],
            )?;
            let id = tx.last_insert_rowid();
            tx.execute(
                "DELETE FROM playback_errors
                 WHERE id NOT IN (
                     SELECT id FROM playback_errors ORDER BY id DESC LIMIT ?1
                 )",
                params![cap],
            )?;
            tx.commit()?;

            Ok(PlaybackErrorRecord {
                id,
                created_at: entry.created_at,
                severity: entry.severity,
                source: entry.source,
                client_name: entry.client_name,
                driver: entry.driver,
                user_id: entry.user_id,
                username: entry.username,
                media_item_id: entry.media_item_id,
                media_title: entry.media_title,
                session_id: entry.session_id,
                hls_session_id: entry.hls_session_id,
                stage: entry.stage,
                delivery_mode: entry.delivery_mode,
                position_seconds: entry.position_seconds,
                target_seconds: entry.target_seconds,
                error_code: entry.error_code,
                message: entry.message,
                details: entry.details,
            })
        })
        .await?
    }

    pub async fn list(
        &self,
        severity: Option<PlaybackErrorSeverity>,
        source: Option<PlaybackErrorSource>,
        limit: usize,
    ) -> Result<Vec<PlaybackErrorRecord>> {
        let clamped_limit = limit.clamp(1, 500) as i64;
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let mut clauses: Vec<&'static str> = Vec::new();
            let mut values: Vec<rusqlite::types::Value> = Vec::new();

            if let Some(sev) = severity {
                clauses.push("severity = ?");
                values.push(rusqlite::types::Value::Text(sev.as_str().to_string()));
            }
            if let Some(src) = source {
                clauses.push("source = ?");
                values.push(rusqlite::types::Value::Text(src.as_str().to_string()));
            }

            let where_sql = if clauses.is_empty() {
                String::new()
            } else {
                format!("WHERE {}", clauses.join(" AND "))
            };
            values.push(rusqlite::types::Value::Integer(clamped_limit));

            let sql = format!(
                "SELECT
                    id, created_at, severity, source, client_name, driver,
                    user_id, username, media_item_id, media_title,
                    session_id, hls_session_id, stage, delivery_mode,
                    position_seconds, target_seconds, error_code, message, details
                 FROM playback_errors
                 {where_sql}
                 ORDER BY id DESC
                 LIMIT ?"
            );
            let mut stmt = c.prepare(&sql)?;
            let rows =
                stmt.query_map(rusqlite::params_from_iter(values), map_playback_error_row)?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .await?
    }

    pub async fn clear_all(&self) -> Result<usize> {
        let conn = self.pool.get().await?;
        conn.interact(|c| {
            let deleted = c.execute("DELETE FROM playback_errors", [])?;
            Ok(deleted)
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::{create_in_memory_pool, initialize_database};
    use kadr_core::events::{
        NewPlaybackError, PlaybackDeliveryMode, PlaybackErrorSeverity, PlaybackErrorSource,
        PlaybackErrorStage,
    };

    fn sample_entry(
        idx: i64,
        severity: PlaybackErrorSeverity,
        source: PlaybackErrorSource,
    ) -> NewPlaybackError {
        NewPlaybackError {
            created_at: 1_700_000_000 + idx,
            severity,
            source,
            client_name: Some("Tizen TV".to_string()),
            driver: Some("Tizen AVPlay".to_string()),
            user_id: Some("u1".to_string()),
            username: Some("boody".to_string()),
            media_item_id: Some(100 + idx),
            media_title: Some(format!("Movie {idx}")),
            session_id: Some(format!("sess-{idx}")),
            hls_session_id: None,
            stage: PlaybackErrorStage::Seek,
            delivery_mode: PlaybackDeliveryMode::Direct,
            position_seconds: Some(30),
            target_seconds: Some(600),
            error_code: format!("ERR_{idx}"),
            message: format!("Failure {idx}"),
            details: Some("codec=hevc".to_string()),
        }
    }

    #[tokio::test]
    async fn insert_list_filter_and_clear_work() {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();
        let repo = PlaybackErrorRepository::new(pool);

        let r1 = repo
            .insert_and_prune(
                &sample_entry(
                    1,
                    PlaybackErrorSeverity::Warning,
                    PlaybackErrorSource::Client,
                ),
                500,
            )
            .await
            .unwrap();
        let r2 = repo
            .insert_and_prune(
                &sample_entry(2, PlaybackErrorSeverity::Error, PlaybackErrorSource::Server),
                500,
            )
            .await
            .unwrap();

        assert!(r2.id > r1.id);

        let all = repo.list(None, None, 100).await.unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].error_code, "ERR_2");
        assert_eq!(all[1].error_code, "ERR_1");

        let only_errors = repo
            .list(Some(PlaybackErrorSeverity::Error), None, 100)
            .await
            .unwrap();
        assert_eq!(only_errors.len(), 1);
        assert_eq!(only_errors[0].error_code, "ERR_2");

        let only_client = repo
            .list(None, Some(PlaybackErrorSource::Client), 100)
            .await
            .unwrap();
        assert_eq!(only_client.len(), 1);
        assert_eq!(only_client[0].error_code, "ERR_1");

        let combined_mismatch = repo
            .list(
                Some(PlaybackErrorSeverity::Error),
                Some(PlaybackErrorSource::Client),
                100,
            )
            .await
            .unwrap();
        assert!(combined_mismatch.is_empty());

        let combined_match = repo
            .list(
                Some(PlaybackErrorSeverity::Error),
                Some(PlaybackErrorSource::Server),
                100,
            )
            .await
            .unwrap();
        assert_eq!(combined_match.len(), 1);
        assert_eq!(combined_match[0].error_code, "ERR_2");

        let limited = repo.list(None, None, 1).await.unwrap();
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].error_code, "ERR_2");

        let deleted = repo.clear_all().await.unwrap();
        assert_eq!(deleted, 2);
        assert!(repo.list(None, None, 100).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn insert_and_prune_enforces_ring_buffer_cap() {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();
        let repo = PlaybackErrorRepository::new(pool);

        for i in 1..=8 {
            repo.insert_and_prune(
                &sample_entry(i, PlaybackErrorSeverity::Error, PlaybackErrorSource::Client),
                5,
            )
            .await
            .unwrap();
        }

        let remaining = repo.list(None, None, 100).await.unwrap();
        assert_eq!(remaining.len(), 5);
        assert_eq!(remaining[0].error_code, "ERR_8");
        assert_eq!(remaining[4].error_code, "ERR_4");
    }
}
