//! SQL 可靠推送后端：复用 `SeaOrmPlugin` 连接池，兼容 SQLite / PostgreSQL / MySQL / TiDB。

mod replay;
mod schema;

pub use schema::{reliable_push_migrations, reliable_push_migrations_with_tables};

use super::tables::{ReliablePushTables, ReliablePushTablesError};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_runtime::procedure::{ReliablePush, Replay};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, DbErr, TransactionTrait};
use serde_json::Value;
use std::time::Duration;

/// 基于 SeaORM 的 SQL 可靠推送实现，兼容 SQLite、PostgreSQL、MySQL 与 TiDB。
#[derive(Clone)]
pub struct SqlPush {
    database: DatabaseConnection,
    namespace: String,
    retention: usize,
    ttl_ms: i64,
    tables: ReliablePushTables,
}

impl std::fmt::Debug for SqlPush {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqlPush")
            .field("backend", &self.database.get_database_backend())
            .field("namespace", &self.namespace)
            .field("retention", &self.retention)
            .field("ttl_ms", &self.ttl_ms)
            .field("tables", &self.tables)
            .finish()
    }
}

impl SqlPush {
    /// 基于已连接的 [`DatabaseConnection`] 构造 SQL 可靠推送存储，默认使用 `"kxed"` 命名空间与默认 `kxed_reliable_push_*` 表名。
    pub fn new(database: DatabaseConnection, retention: usize, ttl: Duration) -> Self {
        Self {
            database,
            namespace: "kxed".to_owned(),
            retention: retention.max(1),
            ttl_ms: duration_ms(ttl).max(1),
            tables: ReliablePushTables::default(),
        }
    }

    /// 配置自定义表名，严格校验标识符与唯一性。
    pub fn with_tables(
        mut self,
        tables: ReliablePushTables,
    ) -> Result<Self, ReliablePushTablesError> {
        tables.validate()?;
        self.tables = tables;
        Ok(self)
    }

    /// 返回当前生效的表名配置。
    pub fn tables(&self) -> &ReliablePushTables {
        &self.tables
    }

    /// 设置应用级命名空间（通常来自 `AppConfig::namespace("kxed")`），使共享库中的不同应用互不串读。
    #[must_use]
    pub fn with_namespace(mut self, namespace: impl Into<String>) -> Self {
        let raw = namespace.into();
        let trimmed = raw.trim();
        self.namespace = if trimmed.is_empty() {
            "kxed".to_owned()
        } else {
            trimmed.to_owned()
        };
        self
    }

    /// 幂等创建默认 `kxed_reliable_push_topics` 与 `kxed_reliable_push_events` 表及索引。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), DbErr> {
        Self::migrate_with_tables(database, &ReliablePushTables::default()).await
    }

    /// 幂等创建自定义表名 [`ReliablePushTables`] 对应的表与索引。
    pub async fn migrate_with_tables(
        database: &DatabaseConnection,
        tables: &ReliablePushTables,
    ) -> Result<(), DbErr> {
        schema::migrate(database, tables).await
    }

    fn scoped_topic(&self, topic: &str) -> String {
        format!("{}:{topic}", self.namespace)
    }

    async fn append_at(
        &self,
        topic: String,
        name: String,
        payload: Value,
        now_ms: i64,
    ) -> Result<(u64, String), AppErr> {
        let topics_table = &self.tables.topics;
        let events_table = &self.tables.events;
        let storage_topic = self.scoped_topic(&topic);
        let candidate_epoch = super::new_epoch();
        let payload_json = serde_json::to_string(&payload).map_err(AppErr::internal)?;
        let backend = self.database.get_database_backend();
        let expires_at = now_ms.saturating_add(self.ttl_ms);
        let txn = self.database.begin().await.map_err(storage_error)?;

        let (seq_i64, epoch): (i64, String) = if backend == DbBackend::MySql {
            let upsert_sql = format!(
                "INSERT INTO {topics_table} (topic, latest_seq, epoch, updated_at) \
                 VALUES (?, 1, ?, ?) \
                 ON DUPLICATE KEY UPDATE \
                 latest_seq = latest_seq + 1, \
                 epoch = CASE WHEN epoch = '' THEN ? ELSE epoch END, \
                 updated_at = ?"
            );
            txn.execute_raw(bind_statement(
                backend,
                &upsert_sql,
                vec![
                    storage_topic.clone().into(),
                    candidate_epoch.clone().into(),
                    now_ms.into(),
                    candidate_epoch.into(),
                    now_ms.into(),
                ],
            ))
            .await
            .map_err(storage_error)?;

            let select_sql =
                format!("SELECT latest_seq, epoch FROM {topics_table} WHERE topic = ?");
            let row = txn
                .query_one_raw(bind_statement(
                    backend,
                    &select_sql,
                    vec![storage_topic.clone().into()],
                ))
                .await
                .map_err(storage_error)?
                .ok_or_else(|| AppErr::internal("reliable_push topic row disappeared"))?;
            (
                row.try_get_by_index::<i64>(0).map_err(storage_error)?,
                row.try_get_by_index::<String>(1).map_err(storage_error)?,
            )
        } else {
            let upsert_sql = format!(
                "INSERT INTO {topics_table} (topic, latest_seq, epoch, updated_at) \
                 VALUES (?, 1, ?, ?) \
                 ON CONFLICT(topic) DO UPDATE \
                 SET latest_seq = {topics_table}.latest_seq + 1, \
                     epoch = CASE \
                         WHEN {topics_table}.epoch = '' THEN excluded.epoch \
                         ELSE {topics_table}.epoch \
                     END, \
                     updated_at = excluded.updated_at \
                 RETURNING latest_seq, epoch"
            );
            let row = txn
                .query_one_raw(bind_statement(
                    backend,
                    &upsert_sql,
                    vec![
                        storage_topic.clone().into(),
                        candidate_epoch.into(),
                        now_ms.into(),
                    ],
                ))
                .await
                .map_err(storage_error)?
                .ok_or_else(|| AppErr::internal("reliable_push upsert returned no row"))?;
            (
                row.try_get_by_index::<i64>(0).map_err(storage_error)?,
                row.try_get_by_index::<String>(1).map_err(storage_error)?,
            )
        };

        let insert_event_sql = format!(
            "INSERT INTO {events_table} (topic, seq, name, payload, expires_at) \
             VALUES (?, ?, ?, ?, ?)"
        );
        txn.execute_raw(bind_statement(
            backend,
            &insert_event_sql,
            vec![
                storage_topic.clone().into(),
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
            format!("DELETE FROM {events_table} WHERE topic = ? AND (seq <= ? OR expires_at <= ?)");
        txn.execute_raw(bind_statement(
            backend,
            &prune_sql,
            vec![storage_topic.into(), cutoff.into(), now_ms.into()],
        ))
        .await
        .map_err(storage_error)?;

        txn.commit().await.map_err(storage_error)?;
        Ok((seq, epoch))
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
        Box::pin(async move { Ok(store.append_at(topic, name, payload, now_ms).await?.0) })
    }

    fn append_with_epoch(
        &self,
        _ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<(u64, Option<String>), AppErr>> {
        let store = self.clone();
        let now_ms = now_unix_ms();
        Box::pin(async move {
            let (seq, epoch) = store.append_at(topic, name, payload, now_ms).await?;
            Ok((seq, Some(epoch)))
        })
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
        Box::pin(async move { store.replay_at(&topic, after, None, limit, now_ms).await })
    }

    fn replay_with_epoch(
        &self,
        _ctx: AppCtx,
        topic: String,
        after: u64,
        epoch: Option<String>,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        let store = self.clone();
        let now_ms = now_unix_ms();
        Box::pin(async move {
            store
                .replay_at(&topic, after, epoch.as_deref(), limit, now_ms)
                .await
        })
    }
}

use crate::seaorm::sql::statement as bind_statement;
use kxed_core::clock::now_unix_ms_i64 as now_unix_ms;
use kxed_utils::time::duration_ms_i64 as duration_ms;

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

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod replay_tests;
