//! SQL 可靠推送后端：复用 `SeaOrmPlugin` 连接池，兼容 SQLite / PostgreSQL / MySQL / TiDB。

mod schema;

pub use schema::reliable_push_migrations;

use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_runtime::procedure::{ReliablePush, Replay, TopicEvent};
use schema::{EVENTS_TABLE, TOPICS_TABLE};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, Statement, TransactionTrait,
    Value as SeaValue,
};
use serde_json::Value;
use std::time::{Duration, UNIX_EPOCH};

/// 基于 SeaORM 的 SQL 可靠推送实现，兼容 SQLite、PostgreSQL、MySQL 与 TiDB。
#[derive(Clone)]
pub struct SqlPush {
    database: DatabaseConnection,
    retention: usize,
    ttl_ms: i64,
}

impl std::fmt::Debug for SqlPush {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqlPush")
            .field("backend", &self.database.get_database_backend())
            .field("retention", &self.retention)
            .field("ttl_ms", &self.ttl_ms)
            .finish()
    }
}

impl SqlPush {
    /// 基于已连接的 [`DatabaseConnection`] 构造 SQL 可靠推送存储。
    pub fn new(database: DatabaseConnection, retention: usize, ttl: Duration) -> Self {
        Self {
            database,
            retention: retention.max(1),
            ttl_ms: duration_ms(ttl).max(1),
        }
    }

    /// 幂等创建 `kxed_reliable_push_topics` 与 `kxed_reliable_push_events` 表及索引。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), DbErr> {
        schema::migrate(database).await
    }

    async fn append_at(
        &self,
        topic: String,
        name: String,
        payload: Value,
        now_ms: i64,
    ) -> Result<u64, AppErr> {
        let payload_json = serde_json::to_string(&payload).map_err(AppErr::internal)?;
        let backend = self.database.get_database_backend();
        let expires_at = now_ms.saturating_add(self.ttl_ms);
        let txn = self.database.begin().await.map_err(storage_error)?;

        let seq_i64: i64 = if backend == DbBackend::MySql {
            let upsert_sql = format!(
                "INSERT INTO {TOPICS_TABLE} (topic, latest_seq, updated_at) \
                 VALUES (?, 1, ?) \
                 ON DUPLICATE KEY UPDATE latest_seq = latest_seq + 1, updated_at = ?"
            );
            txn.execute_raw(bind_statement(
                backend,
                &upsert_sql,
                vec![topic.clone().into(), now_ms.into(), now_ms.into()],
            ))
            .await
            .map_err(storage_error)?;

            let select_sql = format!("SELECT latest_seq FROM {TOPICS_TABLE} WHERE topic = ?");
            let row = txn
                .query_one_raw(bind_statement(
                    backend,
                    &select_sql,
                    vec![topic.clone().into()],
                ))
                .await
                .map_err(storage_error)?
                .ok_or_else(|| AppErr::internal("reliable_push topic row disappeared"))?;
            row.try_get_by_index::<i64>(0).map_err(storage_error)?
        } else {
            let upsert_sql = format!(
                "INSERT INTO {TOPICS_TABLE} (topic, latest_seq, updated_at) \
                 VALUES (?, 1, ?) \
                 ON CONFLICT(topic) DO UPDATE \
                 SET latest_seq = {TOPICS_TABLE}.latest_seq + 1, updated_at = excluded.updated_at \
                 RETURNING latest_seq"
            );
            let row = txn
                .query_one_raw(bind_statement(
                    backend,
                    &upsert_sql,
                    vec![topic.clone().into(), now_ms.into()],
                ))
                .await
                .map_err(storage_error)?
                .ok_or_else(|| AppErr::internal("reliable_push upsert returned no row"))?;
            row.try_get_by_index::<i64>(0).map_err(storage_error)?
        };

        let insert_event_sql = format!(
            "INSERT INTO {EVENTS_TABLE} (topic, seq, name, payload, expires_at) \
             VALUES (?, ?, ?, ?, ?)"
        );
        txn.execute_raw(bind_statement(
            backend,
            &insert_event_sql,
            vec![
                topic.clone().into(),
                seq_i64.into(),
                name.into(),
                payload_json.into(),
                expires_at.into(),
            ],
        ))
        .await
        .map_err(storage_error)?;

        let seq = u64::try_from(seq_i64).unwrap_or(0);
        let cutoff = i64::try_from(seq.saturating_sub(self.retention as u64)).unwrap_or(i64::MAX);
        let prune_sql =
            format!("DELETE FROM {EVENTS_TABLE} WHERE topic = ? AND (seq <= ? OR expires_at <= ?)");
        txn.execute_raw(bind_statement(
            backend,
            &prune_sql,
            vec![topic.into(), cutoff.into(), now_ms.into()],
        ))
        .await
        .map_err(storage_error)?;

        txn.commit().await.map_err(storage_error)?;
        Ok(seq)
    }

    async fn replay_at(
        &self,
        topic: &str,
        after: u64,
        limit: usize,
        now_ms: i64,
    ) -> Result<Replay, AppErr> {
        let backend = self.database.get_database_backend();
        let topic_sql = format!("SELECT latest_seq FROM {TOPICS_TABLE} WHERE topic = ?");
        let Some(topic_row) = self
            .database
            .query_one_raw(bind_statement(
                backend,
                &topic_sql,
                vec![topic.to_owned().into()],
            ))
            .await
            .map_err(storage_error)?
        else {
            return Ok(if after > 0 {
                Replay {
                    events: Vec::new(),
                    lagged: true,
                }
            } else {
                Replay::default()
            });
        };

        let latest_i64 = topic_row
            .try_get_by_index::<i64>(0)
            .map_err(storage_error)?;
        let latest = u64::try_from(latest_i64).unwrap_or(0);
        if after > latest {
            return Ok(Replay {
                events: Vec::new(),
                lagged: true,
            });
        }
        if after == latest {
            return Ok(Replay::default());
        }

        let first_sql =
            format!("SELECT MIN(seq) FROM {EVENTS_TABLE} WHERE topic = ? AND expires_at > ?");
        let first_row = self
            .database
            .query_one_raw(bind_statement(
                backend,
                &first_sql,
                vec![topic.to_owned().into(), now_ms.into()],
            ))
            .await
            .map_err(storage_error)?;
        let first = first_row
            .and_then(|row| row.try_get_by_index::<Option<i64>>(0).ok().flatten())
            .and_then(|seq| u64::try_from(seq).ok());

        let mut events = Vec::new();
        if limit > 0 {
            let after_i64 = i64::try_from(after).unwrap_or(i64::MAX);
            let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
            let events_sql = format!(
                "SELECT seq, name, payload FROM {EVENTS_TABLE} \
                 WHERE topic = ? AND seq > ? AND expires_at > ? \
                 ORDER BY seq ASC LIMIT ?"
            );
            let rows = self
                .database
                .query_all_raw(bind_statement(
                    backend,
                    &events_sql,
                    vec![
                        topic.to_owned().into(),
                        after_i64.into(),
                        now_ms.into(),
                        limit_i64.into(),
                    ],
                ))
                .await
                .map_err(storage_error)?;
            events.reserve(rows.len());
            for row in rows {
                let seq_i64 = row.try_get_by_index::<i64>(0).map_err(storage_error)?;
                let name = row.try_get_by_index::<String>(1).map_err(storage_error)?;
                let payload_raw = row.try_get_by_index::<String>(2).map_err(storage_error)?;
                let payload =
                    serde_json::from_str::<Value>(&payload_raw).map_err(AppErr::internal)?;
                events.push(TopicEvent {
                    seq: u64::try_from(seq_i64).unwrap_or(0),
                    name,
                    payload,
                });
            }
        }

        let highest = events.last().map_or(latest, |event| event.seq.max(latest));
        let truncated = match first {
            Some(first) => first > 1 && after < first - 1,
            None => after < highest,
        };
        let more = if limit == 0 {
            highest > after
        } else {
            events.len() == limit && events.last().is_some_and(|event| event.seq < highest)
        };
        Ok(Replay {
            events,
            lagged: truncated || more,
        })
    }
}

impl ReliablePush for SqlPush {
    fn append(
        &self,
        _ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<u64, AppErr>> {
        let store = self.clone();
        let now_ms = now_unix_ms();
        Box::pin(async move { store.append_at(topic, name, payload, now_ms).await })
    }

    fn replay(
        &self,
        _ctx: AppCtx,
        topic: String,
        after: u64,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        let store = self.clone();
        let now_ms = now_unix_ms();
        Box::pin(async move { store.replay_at(&topic, after, limit, now_ms).await })
    }
}

/// 语句统一使用 `?` 占位符，PostgreSQL 在此自动改写为 `$1, $2, ...`。
fn bind_statement(backend: DbBackend, sql: &str, values: Vec<SeaValue>) -> Statement {
    if backend != DbBackend::Postgres {
        return Statement::from_sql_and_values(backend, sql, values);
    }
    let mut rewritten = String::with_capacity(sql.len() + 16);
    let mut index = 0_usize;
    for ch in sql.chars() {
        if ch == '?' {
            index += 1;
            rewritten.push('$');
            rewritten.push_str(&index.to_string());
        } else {
            rewritten.push(ch);
        }
    }
    Statement::from_sql_and_values(backend, rewritten, values)
}

fn now_unix_ms() -> i64 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(i64::MAX)
}

fn duration_ms(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

fn storage_error(error: DbErr) -> AppErr {
    tracing::debug!(error = %error, "sql reliable_push query failed");
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "reliable_push SQL storage unavailable",
    )
    .with_code("database_unavailable")
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;
