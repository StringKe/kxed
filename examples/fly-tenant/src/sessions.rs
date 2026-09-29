//! cookie session 放进共享 SQLite：请求落到任何进程都读到同一条 record，进程被 SIGKILL 后登录态仍在。

use crate::db::{self, Db};
use kxed::plugins::session::tower_sessions::session::Id;
use kxed::plugins::session::tower_sessions::session_store::{Error, Result};
use kxed::plugins::session::{LoadedRecord, SessionBackend, StoredRecord};

/// 每次写入顺带删掉一小批过期行，不需要单独的清理任务，也不会一次锁住整张表。
const EXPIRED_SWEEP_BATCH: i64 = 64;

#[derive(Clone)]
pub struct SqliteSessions {
    db: Db,
}

impl std::fmt::Debug for SqliteSessions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SqliteSessions")
    }
}

impl SqliteSessions {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    async fn sweep(&self) -> Result<()> {
        db::execute(&self.db, "DELETE FROM fly_sessions WHERE id IN (SELECT id FROM fly_sessions WHERE expires_at <= ? LIMIT ?)", vec![db::now().into(), EXPIRED_SWEEP_BATCH.into()])
            .await
            .map(drop)
            .map_err(backend)
    }
}

fn backend(error: kxed::plugins::auth::sea_orm::DbErr) -> Error {
    tracing::warn!(%error, "session store query failed");
    Error::Backend("session store unavailable".to_owned())
}

#[async_trait::async_trait]
impl SessionBackend for SqliteSessions {
    async fn create(&self, id: &Id, record: &StoredRecord) -> Result<bool> {
        self.sweep().await?;
        let inserted = db::execute(
            &self.db,
            "INSERT OR IGNORE INTO fly_sessions (id, bytes, expires_at) VALUES (?, ?, ?)",
            vec![
                id.to_string().into(),
                record.bytes.clone().into(),
                record.expiry.unix_timestamp().into(),
            ],
        )
        .await
        .map_err(backend)?;
        Ok(inserted == 1)
    }

    async fn save(&self, id: &Id, record: &StoredRecord) -> Result<()> {
        db::execute(
            &self.db,
            "INSERT INTO fly_sessions (id, bytes, expires_at) VALUES (?, ?, ?) ON CONFLICT (id) DO UPDATE SET bytes = excluded.bytes, expires_at = excluded.expires_at",
            vec![id.to_string().into(), record.bytes.clone().into(), record.expiry.unix_timestamp().into()],
        )
        .await
        .map(drop)
        .map_err(backend)
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> Result<LoadedRecord> {
        let row = db::one(&self.db, "SELECT CASE WHEN length(bytes) <= ? THEN bytes END AS bytes FROM fly_sessions WHERE id = ? AND expires_at > ?", vec![(max_bytes as i64).into(), id.to_string().into(), db::now().into()])
            .await
            .map_err(backend)?;
        let Some(row) = row else {
            return Ok(LoadedRecord::Missing);
        };
        let bytes: Option<Vec<u8>> = row.try_get("", "bytes").map_err(backend)?;
        Ok(bytes.map_or(LoadedRecord::Oversized, LoadedRecord::Encoded))
    }

    async fn delete(&self, id: &Id) -> Result<()> {
        db::execute(
            &self.db,
            "DELETE FROM fly_sessions WHERE id = ?",
            vec![id.to_string().into()],
        )
        .await
        .map(drop)
        .map_err(backend)
    }
}
