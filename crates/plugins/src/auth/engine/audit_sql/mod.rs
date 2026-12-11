//! 内置 SQL 授权审计接收器（[`SqlAuthzAuditSink`]）：将 `authz_decision` 与 `authz_change`
//! 全量持久化到标准审计日志表，支持同事务写入、SeaORM 迁移与按类型查询。

mod storage;
mod worker;

use crate::seaorm::audit::history::{
    table, AuditLogStore, AuditTables, AuditTablesError, SqlAuditLogStore, DEFAULT_AUDIT_LOG_TABLE,
};
use kxed_core::auth::AuthzError;
use parking_lot::Mutex;
use sea_orm::DatabaseConnection;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use worker::AuditWorker;

/// 授权审计写入的默认表名（与 `#[audit(history)]`、`AuthPlugin::with_audit_log` 共用 `kxed_audit_log`）。
pub const AUTHZ_AUDIT_LOG_TABLE: &str = DEFAULT_AUDIT_LOG_TABLE;

/// 授权审计异步写入队列默认容量（有界背压，防止慢查询或高 QPS 下无限堆积导致 OOM）。
pub const DEFAULT_AUDIT_QUEUE_CAPACITY: usize = 4096;

/// 后台异步批量写入的单批最大条数（与 `seaorm::audit` 多行 `INSERT` 分块上限对齐）。
pub const DEFAULT_AUDIT_BATCH_SIZE: usize = 64;

/// 后台异步批量写入的最大聚合等待间隔（毫秒）。
pub const DEFAULT_AUDIT_FLUSH_INTERVAL_MS: u64 = 200;

/// 持久化后的单条授权审计记录视图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthzAuditRow {
    pub id: i64,
    pub kind: String,
    pub subject: String,
    pub subject_id: String,
    pub tenant_id: String,
    pub action: String,
    pub changes_json: String,
    pub actor_type: String,
    pub actor_id: String,
}

struct AuditSinkInner {
    db: DatabaseConnection,
    tables: AuditTables,
    store: Arc<dyn AuditLogStore>,
    capacity: usize,
    batch_size: usize,
    flush_interval: Duration,
    worker: Mutex<Option<AuditWorker>>,
    dropped_events: AtomicU64,
}

/// 基于 SeaORM / [`AuditLogStore`] 的内置授权审计接收器（默认落库 `kxed_audit_log`）。
/// 通过有界后台队列异步落库（丢弃计数见 [`Self::dropped_events_total`]），并支持同事务写入与按类型查询。
#[derive(Clone)]
pub struct SqlAuthzAuditSink {
    inner: Arc<AuditSinkInner>,
}

impl SqlAuthzAuditSink {
    pub fn new(db: DatabaseConnection) -> Self {
        Self::with_tables(db, AuditTables::default())
    }

    /// 使用指定有界队列容量创建授权审计接收器（最小为 `1`）。
    pub fn with_capacity(db: DatabaseConnection, capacity: usize) -> Self {
        Self::with_tables_and_capacity(db, AuditTables::default(), capacity)
    }

    /// 使用自定义 [`AuditTables`] 创建授权审计接收器。
    pub fn with_tables(db: DatabaseConnection, tables: AuditTables) -> Self {
        Self::with_tables_and_capacity(db, tables, DEFAULT_AUDIT_QUEUE_CAPACITY)
    }

    /// 按统一前缀创建授权审计接收器（如 `"app"` -> `app_audit_log`）。
    pub fn with_table_prefix(
        db: DatabaseConnection,
        prefix: &str,
    ) -> Result<Self, AuditTablesError> {
        Ok(Self::with_tables(db, AuditTables::with_prefix(prefix)?))
    }

    /// 使用自定义 [`AuditTables`] 与有界队列容量创建授权审计接收器。
    pub fn with_tables_and_capacity(
        db: DatabaseConnection,
        tables: AuditTables,
        capacity: usize,
    ) -> Self {
        let store: Arc<dyn AuditLogStore> =
            Arc::new(SqlAuditLogStore::new(db.clone(), tables.clone()));
        let sink = Self {
            inner: Arc::new(AuditSinkInner {
                db,
                tables,
                store,
                capacity: capacity.max(1),
                batch_size: DEFAULT_AUDIT_BATCH_SIZE,
                flush_interval: Duration::from_millis(DEFAULT_AUDIT_FLUSH_INTERVAL_MS),
                worker: Mutex::new(None),
                dropped_events: AtomicU64::new(0),
            }),
        };
        sink.ensure_worker();
        sink
    }

    /// 注入自定义 [`AuditLogStore`] 创建授权审计接收器。
    pub fn with_store(db: DatabaseConnection, store: Arc<dyn AuditLogStore>) -> Self {
        Self::with_store_and_capacity(db, store, DEFAULT_AUDIT_QUEUE_CAPACITY)
    }

    /// 注入自定义 [`AuditLogStore`] 与队列容量创建授权审计接收器。
    pub fn with_store_and_capacity(
        db: DatabaseConnection,
        store: Arc<dyn AuditLogStore>,
        capacity: usize,
    ) -> Self {
        let sink = Self {
            inner: Arc::new(AuditSinkInner {
                db,
                tables: AuditTables::default(),
                store,
                capacity: capacity.max(1),
                batch_size: DEFAULT_AUDIT_BATCH_SIZE,
                flush_interval: Duration::from_millis(DEFAULT_AUDIT_FLUSH_INTERVAL_MS),
                worker: Mutex::new(None),
                dropped_events: AtomicU64::new(0),
            }),
        };
        sink.ensure_worker();
        sink
    }

    /// 当前配置的审计日志表名。
    pub fn tables(&self) -> &AuditTables {
        &self.inner.tables
    }

    /// 返回因队列已满、worker 通道关闭或缺少 Tokio 运行时而丢弃的审计事件总数。
    pub fn dropped_events_total(&self) -> u64 {
        self.inner.dropped_events.load(Ordering::Relaxed)
    }

    /// 幂等建表（与 `audit::history_migrations_with(tables)` 同源）。
    pub async fn ensure_schema(&self) -> Result<(), AuthzError> {
        let dialect = crate::seaorm::dialect(&self.inner.db)
            .await
            .map_err(|err| AuthzError::Unavailable(format!("detect sql dialect failed: {err}")))?;
        table::create_with(&self.inner.db, dialect, &self.inner.tables)
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!(
                    "failed to create {} table: {err}",
                    self.inner.tables.audit_log
                ))
            })
    }
}

/// 返回授权审计依赖的默认 `kxed_audit_log` SeaORM 迁移集合（与 `seaorm::audit::history_migrations()` 同源）。
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub fn authz_audit_migrations() -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
    crate::seaorm::audit::history_migrations()
}

/// 返回授权审计依赖的自定义 [`AuditTables`] SeaORM 迁移集合。
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub fn authz_audit_migrations_with(
    tables: AuditTables,
) -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
    crate::seaorm::audit::history::history_migrations_with(tables)
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests {
    use super::*;
    use crate::auth::engine::audit::AuthzAuditSink;
    use kxed_core::audit::{AuthzDecisionEvent, AuthzDecisionOutcome, AUDIT_KIND_AUTHZ_DECISION};
    use kxed_core::auth::EntityUid;
    use sea_orm::Database;

    #[tokio::test]
    async fn sql_authz_audit_sink_supports_custom_table_prefix() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let sink = SqlAuthzAuditSink::with_table_prefix(db.clone(), "iam").unwrap();
        assert_eq!(sink.tables().audit_log, "iam_audit_log");
        sink.ensure_schema().await.unwrap();

        let event = AuthzDecisionEvent {
            kind: std::borrow::Cow::Borrowed(AUDIT_KIND_AUTHZ_DECISION),
            request_id: Some("req-1".to_owned()),
            principal: EntityUid::new("User", "u1").unwrap(),
            impersonator: None,
            on_behalf_of: None,
            credential_id: None,
            tenant: Some("t1".to_owned()),
            action: "read".to_owned(),
            resource: Some(EntityUid::new("Doc", "d1").unwrap()),
            resource_type: Some("Doc".to_owned()),
            outcome: AuthzDecisionOutcome::Allow,
            determining_policies: vec!["p1".to_owned()],
            reason_code: "allow".to_owned(),
            errors: vec![],
            duration_us: 42,
            auth_scheme: None,
            is_restricted_token: false,
            client_ip: None,
            metadata: std::collections::BTreeMap::new(),
        };
        sink.record_decision(event);
        sink.flush().await.unwrap();

        let decisions = sink.query_decisions(10).await.unwrap();
        assert_eq!(decisions.len(), 1);
        assert_eq!(decisions[0].action, "read");
        assert_eq!(decisions[0].tenant.as_deref(), Some("t1"));
        sink.shutdown().await.unwrap();
    }
}
